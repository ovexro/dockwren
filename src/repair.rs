//! Repairs of installed apps that must happen BEFORE the panel removes or recreates their
//! containers, or copies their data.
//!
//! n8n (template version 1, up to v0.1.176) ran as root but mounted `./data` at
//! `/home/node/.n8n`, so n8n wrote its database to `/root/.n8n` INSIDE the container: nothing
//! reached the backups, and a recreated container started empty. Changing the mount alone would
//! delete the data of every existing install, so it is copied out of the old container first.
//! Called from `runner::bring_up`, `runner::take_down`, `backup::snapshot_with` and
//! `update::update`; anything that can destroy a container goes through one of them.

use std::path::Path;
use std::process::Stdio;

use crate::runner::{self, Instance};

const N8N_OLD: &str = "./data:/home/node/.n8n";
const N8N_NEW: &str = "./data:/root/.n8n";

/// Whether this installed Compose file is the n8n layout that loses its data.
fn n8n_needs_repair(compose: &str) -> bool {
    compose.contains(N8N_OLD) && compose.contains("image: n8nio/n8n")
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
    if !n8n_needs_repair(&compose) {
        return Ok(());
    }
    log("repairing n8n: its data is inside the container, copying it to the data folder first");
    let id = runner::compose(inst, &["ps", "-a", "-q", "n8n"])
        .await?
        .trim()
        .to_string();
    let was_running = !runner::compose(inst, &["ps", "-q", "--status", "running", "n8n"])
        .await?
        .trim()
        .is_empty();
    if id.is_empty() {
        log("WARNING: the n8n container no longer exists, so the data it held cannot be copied");
    } else {
        // Stopped first, so the SQLite database is closed and whole.
        runner::compose(inst, &["stop", "n8n"]).await?;
        if let Err(e) = copy_out(inst, &id, &inst.dir.join("data")).await {
            if was_running {
                let _ = runner::compose(inst, &["start", "n8n"]).await;
            }
            return Err(format!(
                "n8n data could not be saved, nothing was changed: {e}"
            ));
        }
    }
    crate::update::replace_file(&file, &compose.replace(N8N_OLD, N8N_NEW), 0o640)?;
    if !id.is_empty() {
        let up: &[&str] = if was_running {
            &["up", "-d", "n8n"]
        } else {
            &["up", "--no-start", "n8n"]
        };
        runner::compose(inst, up).await?;
    }
    log("n8n repaired: its data is now in the data folder and in backups");
    Ok(())
}

/// Copies `/root/.n8n` of the (stopped) container into `dest`. Docker creates the data folder as
/// root, which the panel's user cannot write, so `docker cp` only produces the tar stream and a
/// throwaway root container unpacks it.
async fn copy_out(inst: &Instance, id: &str, dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let dest = std::fs::canonicalize(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let image = crate::backup::helper_image(inst).await?;
    let data = inst.dir.parent().and_then(Path::parent);
    let mut cp = runner::docker_command(data)
        .arg("cp")
        .arg(format!("{id}:/root/.n8n/."))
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
        .args(["--entrypoint", "tar"])
        .args(crate::backup::HELPER_LIMITS)
        .arg("--mount")
        .arg(format!("type=bind,source={},target=/dest", dest.display()))
        .args([&image, "-xf", "-", "-C", "/dest"])
        .stdin(stream)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run docker: {e}"))?;
    let (cp, unpack) = tokio::join!(cp.wait_with_output(), unpack.wait_with_output());
    let cp = cp.map_err(|e| format!("docker cp: {e}"))?;
    let unpack = unpack.map_err(|e| format!("docker run: {e}"))?;
    let err = String::from_utf8_lossy(&cp.stderr);
    // A container that never started n8n has no such folder: nothing to save.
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

    #[test]
    fn only_the_old_n8n_layout_is_repaired() {
        let old = "services:\n  n8n:\n    image: n8nio/n8n:3.7.4\n    volumes:\n      - ./data:/home/node/.n8n\n";
        assert!(n8n_needs_repair(old));
        assert!(!n8n_needs_repair(&old.replace(N8N_OLD, N8N_NEW)));
        assert!(!n8n_needs_repair(
            &old.replace("n8nio/n8n:3.7.4", "other/app:1")
        ));
        let shipped = include_str!("../apps/n8n/compose.yaml");
        assert!(shipped.contains(N8N_NEW) && !n8n_needs_repair(shipped));
    }
}
