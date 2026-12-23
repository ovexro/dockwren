//! Repairs of installed apps that must happen BEFORE the panel removes or recreates their
//! containers, or copies their data.
//!
//! Some templates kept user data inside the container (or in a Docker volume without a name), where
//! no backup reaches it: n8n up to v0.1.176, Stirling-PDF, Kimai and Wiki.js up to v0.1.178.
//! Adding the mount alone would leave that data behind, so it is copied out of the old container
//! first. Called from `runner::bring_up`, `runner::take_down`, `backup::snapshot_with` and
//! `update::update`; anything that can destroy a container goes through one of them.

use std::path::Path;
use std::process::Stdio;

use crate::runner::{self, Instance};

struct Repair {
    service: &'static str,
    image: &'static str,
    /// A mount line of the old layout.
    old: &'static str,
    /// What takes its place.
    new: &'static str,
    /// A mount only the new layout has.
    done: &'static str,
    /// (folder inside the old container, folder inside the instance)
    copies: &'static [(&'static str, &'static str)],
}

const REPAIRS: &[Repair] = &[
    Repair {
        service: "n8n",
        image: "image: n8nio/n8n",
        old: "./data:/home/node/.n8n",
        new: "./data:/root/.n8n",
        done: "./data:/root/.n8n",
        copies: &[("/root/.n8n", "data")],
    },
    Repair {
        service: "stirling-pdf",
        image: "image: stirlingtools/stirling-pdf",
        old: "- ./config:/configs\n",
        new: "- ./config:/configs\n      - ./custom-files:/customFiles\n      - ./storage:/storage\n",
        done: "./storage:/storage",
        copies: &[("/customFiles", "custom-files"), ("/storage", "storage")],
    },
    Repair {
        service: "kimai",
        image: "image: kimai/kimai2",
        old: "- ./plugins:/opt/kimai/var/plugins\n",
        new: "- ./plugins:/opt/kimai/var/plugins\n      - ./invoices:/opt/kimai/var/invoices\n      - ./export:/opt/kimai/var/export\n",
        done: "./invoices:/opt/kimai/var/invoices",
        copies: &[
            ("/opt/kimai/var/invoices", "invoices"),
            ("/opt/kimai/var/export", "export"),
        ],
    },
    Repair {
        service: "wikijs",
        image: "image: ghcr.io/requarks/wiki",
        old: "- ./data:/wiki/data\n",
        new: "- ./data:/wiki/data\n      - ./data/content:/wiki/data/content\n      - ./data/repo:/wiki/data/repo\n",
        done: "./data/repo:/wiki/data/repo",
        copies: &[
            ("/wiki/data/content", "data/content"),
            ("/wiki/data/repo", "data/repo"),
        ],
    },
];

/// The repair this installed Compose file needs, if any.
fn needed(compose: &str) -> Option<&'static Repair> {
    REPAIRS
        .iter()
        .find(|r| compose.contains(r.image) && compose.contains(r.old) && !compose.contains(r.done))
}

/// Does nothing (and runs no Docker command) unless the app needs it. An error means the data
/// could not be saved: the caller must not remove or recreate the containers.
pub async fn before_containers_change(
    inst: &Instance,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<(), String> {
    let file = inst.dir.join("compose.yaml");
    if inst.dir.join(runner::PROJECT_FILE).is_file() {
        return Ok(()); // a user's own stack, not our template
    }
    let Ok(compose) = std::fs::read_to_string(&file) else {
        return Ok(());
    };
    let Some(r) = needed(&compose) else {
        return Ok(());
    };
    let app = r.service;
    log(&format!(
        "repairing {app}: it has data inside the container, copying it out first"
    ));
    let id = runner::compose(inst, &["ps", "-a", "-q", app])
        .await?
        .trim()
        .to_string();
    let was_running = !runner::compose(inst, &["ps", "-q", "--status", "running", app])
        .await?
        .trim()
        .is_empty();
    // A top folder is created here even with nothing to copy: a backup needs it to exist. A nested
    // one lies in a folder Docker owns and is made by the unpacking container.
    for (_, dest) in r.copies.iter().filter(|(_, d)| !d.contains('/')) {
        std::fs::create_dir_all(inst.dir.join(dest)).map_err(|e| format!("{dest}: {e}"))?;
    }
    if id.is_empty() {
        log(&format!(
            "WARNING: the {app} container no longer exists, so the data it held cannot be copied"
        ));
    } else {
        // Stopped first, so that databases are closed and files whole.
        runner::compose(inst, &["stop", app]).await?;
        for (from, dest) in r.copies {
            if let Err(e) = copy_out(inst, &id, from, dest).await {
                if was_running {
                    let _ = runner::compose(inst, &["start", app]).await;
                }
                return Err(format!(
                    "{app} data could not be saved, nothing was changed: {e}"
                ));
            }
        }
    }
    crate::update::replace_file(&file, &compose.replacen(r.old, r.new, 1), 0o640)?;
    if !id.is_empty() {
        let up: &[&str] = if was_running {
            &["up", "-d", app]
        } else {
            &["up", "--no-start", app]
        };
        runner::compose(inst, up).await?;
    }
    log(&format!(
        "{app} repaired: its data is now in the instance folder and in backups"
    ));
    Ok(())
}

/// Copies the folder `from` of the (stopped) container into `rel` inside the instance. Docker
/// creates these folders as root, which the panel's user cannot write, so `docker cp` only produces
/// the tar stream and a throwaway root container unpacks it. That container sees only the top
/// folder of `rel`: a link the app planted below it cannot lead anywhere else.
async fn copy_out(inst: &Instance, id: &str, from: &str, rel: &str) -> Result<(), String> {
    let (top, below) = rel.split_once('/').unwrap_or((rel, "."));
    let dest = inst.dir.join(top);
    std::fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let dest = std::fs::canonicalize(dest).map_err(|e| format!("{top}: {e}"))?;
    let image = crate::backup::helper_image(inst).await?;
    let data = inst.dir.parent().and_then(Path::parent);
    let mut cp = runner::docker_command(data)
        .arg("cp")
        .arg(format!("{id}:{from}/."))
        .arg("-")
        // The CLI looks `-` up in the current folder, which the panel may not be able to read.
        .current_dir(&inst.dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run docker: {e}"))?;
    let stream: Stdio = cp
        .stdout
        .take()
        .ok_or("docker cp has no output")?
        .try_into()
        .map_err(|e| format!("docker cp: {e}"))?;
    let unpack = runner::docker_command(data)
        .args(["run", "--rm", "-i", "--network", "none", "--user", "0"])
        .args(["--entrypoint", "sh"])
        .args(crate::backup::HELPER_LIMITS)
        .arg("--mount")
        .arg(format!("type=bind,source={},target=/dest", dest.display()))
        .arg(&image)
        .args([
            "-c",
            r#"mkdir -p "/dest/$1" && tar -xf - -C "/dest/$1""#,
            "sh",
            below,
        ])
        .stdin(stream)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run docker: {e}"))?;
    let (cp, unpack) = tokio::join!(cp.wait_with_output(), unpack.wait_with_output());
    let cp = cp.map_err(|e| format!("docker cp: {e}"))?;
    let unpack = unpack.map_err(|e| format!("docker run: {e}"))?;
    let err = String::from_utf8_lossy(&cp.stderr);
    // The app never made this folder: nothing to save.
    if err.contains("Could not find the file") {
        return Ok(());
    }
    if !cp.status.success() {
        return Err(format!("docker cp: {}", err.trim()));
    }
    if !unpack.status.success() {
        let err = String::from_utf8_lossy(&unpack.stderr);
        return Err(format!("unpacking: {}", err.trim()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Takes the added (or changed) mounts of a shipped Compose file back to the old layout.
    fn old_layout(shipped: &str, r: &Repair) -> String {
        assert!(shipped.contains(r.done), "{}: {}", r.service, r.done);
        if r.old.ends_with('\n') {
            let added: Vec<&str> = r.new[r.old.len()..].lines().map(str::trim).collect();
            shipped
                .lines()
                .filter(|l| !added.contains(&l.trim()))
                .map(|l| format!("{l}\n"))
                .collect()
        } else {
            shipped.replace(r.new, r.old)
        }
    }

    #[test]
    fn only_an_old_layout_is_repaired() {
        let shipped = [
            include_str!("../apps/n8n/compose.yaml"),
            include_str!("../apps/stirling-pdf/compose.yaml"),
            include_str!("../apps/kimai/compose.yaml"),
            include_str!("../apps/wikijs/compose.yaml"),
        ];
        assert_eq!(shipped.len(), REPAIRS.len());
        for (compose, r) in shipped.iter().zip(REPAIRS) {
            assert!(needed(compose).is_none(), "{} shipped", r.service);
            let old = old_layout(compose, r);
            assert_eq!(needed(&old).map(|r| r.service), Some(r.service));
            let repaired = old.replacen(r.old, r.new, 1);
            assert!(needed(&repaired).is_none(), "{} repaired twice", r.service);
            for (from, rel) in r.copies {
                let line = format!("./{rel}:{from}");
                assert!(repaired.contains(&line), "{}: {line}", r.service);
                assert!(compose.contains(&line), "{}: {line}", r.service);
            }
            let other = old.replace(r.image, "image: other/app");
            assert!(needed(&other).is_none());
        }
    }
}
