//! Real restore test: restore the newest snapshot of an app into a throwaway copy
//! (own name, own ports, own folder), wait until it is healthy, then delete the copy.
//! Unlike `verify`, which only reads the archive, this proves the snapshot comes back to life.
//! The live app is never touched.

use std::path::{Path, PathBuf};

use crate::runner::{self, Instance};
use crate::template::Template;

/// Free memory (MiB) below which the test is skipped: a second copy must not starve the live apps.
pub(crate) const MIN_FREE_MIB: u64 = 1024;

/// Days between passing tests of the same app when run from the schedule.
pub const EVERY_DAYS: u64 = 6;

pub fn root(data_dir: &Path) -> PathBuf {
    data_dir.join("restore-test")
}

fn stamp_file(data_dir: &Path, name: &str) -> PathBuf {
    root(data_dir).join(format!("last-{name}"))
}

/// Epoch of the last passing test of `name`.
pub fn last_pass(data_dir: &Path, name: &str) -> Option<u64> {
    std::fs::read_to_string(stamp_file(data_dir, name))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Is a scheduled test due for `name`?
pub fn due(data_dir: &Path, name: &str, now: u64) -> bool {
    last_pass(data_dir, name).is_none_or(|t| now.saturating_sub(t) >= EVERY_DAYS * 86_400)
}

pub(crate) fn available_mib() -> Option<u64> {
    let m = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = m
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some(kb / 1024)
}

/// Name of the throwaway copy of `name`: valid instance name, never equal to a real one's prefix style.
fn test_name(name: &str) -> String {
    let mut n = format!("rt-{name}");
    n.truncate(31);
    while n.ends_with('-') {
        n.pop();
    }
    n
}

/// Delete a throwaway directory. Files written by containers belong to root, so they are
/// removed from inside a container first; the (now empty) folder is removed last.
pub(crate) async fn wipe(inst: &Instance, root: &Path, prefix: &str, image: Option<&str>) {
    // Safety: only ever a direct child of `root` whose name starts with `prefix` (`rt-` below
    // `<data>/restore-test/`; a clone's own name below `<data>/instances/`).
    let ok = inst.dir.parent() == Some(root)
        && inst
            .dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(prefix));
    if !ok {
        return;
    }
    let _ = runner::compose(inst, &["down", "-v"]).await;
    if let Some(image) = image
        && let Ok(rd) = std::fs::read_dir(&inst.dir)
    {
        let names: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .map(|n| format!("/d/{n}"))
            .collect();
        if !names.is_empty() {
            let mut cmd = tokio::process::Command::new("docker");
            if let Some(data) = root.parent() {
                cmd.env("DOCKER_CONFIG", data.join("docker-config"));
            }
            let _ = cmd
                .args([
                    "run",
                    "--rm",
                    "--network",
                    "none",
                    "--user",
                    "0",
                    "--entrypoint",
                    "rm",
                ])
                .args(crate::backup::HELPER_LIMITS)
                .arg("-v")
                .arg(format!("{}:/d", inst.dir.display()))
                .arg(image)
                .arg("-rf")
                .args(&names)
                .output()
                .await;
        }
    }
    let _ = std::fs::remove_dir_all(&inst.dir);
}

/// Restore the newest snapshot of `live` into a throwaway copy and delete it again.
/// `Ok(None)` = skipped (reason logged), `Ok(Some(snapshot))` = passed.
pub async fn run(
    data_dir: &Path,
    live: &Instance,
    t: &Template,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<Option<String>, String> {
    // The copy is named `rt-<app>`, so its Compose project is `dockwren-rt-<app>`. A real app of that
    // name would share the project, and the clean-up (`down -v`) would reach its containers.
    if data_dir
        .join("instances")
        .join(test_name(&live.name))
        .exists()
    {
        log(&format!(
            "skipped: an app named {} exists; rt- names are reserved for restore tests, rename it",
            test_name(&live.name)
        ));
        return Ok(None);
    }
    if !t.manifest.lan_ports.is_empty() {
        log("skipped: this app uses fixed network ports that a second copy would clash with");
        return Ok(None);
    }
    if !crate::backup::external_paths(live, &t.manifest.backup.paths).is_empty() {
        log(
            "skipped: this app keeps its data in a linked folder elsewhere, which a throwaway copy would not have",
        );
        return Ok(None);
    }
    if let Some(m) = available_mib()
        && m < MIN_FREE_MIB
    {
        log(&format!(
            "skipped: only {m} MiB of memory free (need {MIN_FREE_MIB})"
        ));
        return Ok(None);
    }
    let backups = data_dir.join("backups");
    let snaps = crate::backup::list(&backups, &live.name);
    let snap = snaps
        .iter()
        .rev()
        .find(|p| !p.join(crate::backup::SAFETY_MARK).exists())
        .or(snaps.last())
        .ok_or("no snapshot to test")?
        .clone();
    let snap_name = snap
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("bad snapshot name")?
        .to_string();

    if let Err(e) = crate::stackcopy::enough_disk(data_dir, &snap).await {
        log(&format!("skipped: {e}"));
        return Ok(None);
    }
    let root = root(data_dir);
    let tname = test_name(&live.name);
    if !runner::valid_name(&tname) {
        return Err(format!("cannot name a test copy of {}", live.name));
    }
    let dir = root.join(&tname);
    let inst = Instance {
        name: tname.clone(),
        dir: dir.clone(),
    };
    // A crashed earlier test may have left its copy behind.
    if dir.exists() {
        log("removing a leftover test copy");
        wipe(&inst, &root, "rt-", None).await;
        if dir.exists() {
            return Err(format!("cannot clear {}", dir.display()));
        }
    }
    let _ = std::fs::remove_dir_all(root.join("backups").join(&tname));

    // Throwaway copy: same files, own name and ports.
    let files = || -> Result<(), String> {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o750)
            .create(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        for f in [
            "compose.yaml",
            "compose.override.yaml",
            crate::limits::YAML,
            crate::logcap::YAML,
            "state.toml",
        ] {
            let from = live.dir.join(f);
            if from.is_file() {
                std::fs::copy(&from, dir.join(f)).map_err(|e| format!("{f}: {e}"))?;
            }
        }
        Ok(())
    };
    let setup = async {
        files()?;
        let mut env = runner::read_env(&live.dir)?;
        let mut taken = runner::claimed_ports(live.dir.parent().unwrap_or(&live.dir));
        // Fixed ports and host folders of a pasted or adopted stack live in its compose file.
        let plan = if t.manifest.app.id == "custom" {
            crate::stackcopy::prepare(live, &dir, &mut taken).await?
        } else {
            Default::default()
        };
        let web = env.get("WEB_PORT").and_then(|v| v.parse::<u16>().ok());
        let compose = runner::compose_text(&live.dir);
        for (k, v) in env.iter_mut() {
            if runner::is_host_port(&compose, k) && v.parse::<u16>().is_ok() {
                let p = crate::install::allocate(&taken, &crate::install::port_is_free)?;
                taken.insert(p);
                *v = p.to_string();
            }
        }
        if let Some(n) = web.and_then(|o| plan.ports.get(&o)) {
            env.insert("WEB_PORT".into(), n.to_string());
        }
        env.insert("INSTANCE_NAME".into(), tname.clone());
        crate::install::write_env(&dir, &env).map_err(|e| format!(".env: {e}"))?;
        let link_dir = root.join("backups").join(&tname);
        std::fs::create_dir_all(&link_dir).map_err(|e| format!("{}: {e}", link_dir.display()))?;
        std::os::unix::fs::symlink(&snap, link_dir.join(&snap_name))
            .map_err(|e| format!("snapshot link: {e}"))
    }
    .await;
    if let Err(e) = setup {
        wipe(&inst, &root, "rt-", None).await;
        let _ = std::fs::remove_dir_all(root.join("backups").join(&tname));
        return Err(e);
    }

    log(&format!(
        "restoring snapshot {snap_name} into a throwaway copy ({tname})"
    ));
    let image = crate::backup::helper_image(&inst).await.ok();
    let result = crate::backup::restore(
        &root.join("backups"),
        &inst,
        t,
        Some(&snap_name),
        false,
        log,
    )
    .await;
    log("deleting the throwaway copy");
    wipe(&inst, &root, "rt-", image.as_deref()).await;
    let _ = std::fs::remove_dir_all(root.join("backups").join(&tname));
    result.map_err(|e| format!("restore test of snapshot {snap_name} failed: {e}"))?;
    let now = crate::schedule::now();
    let _ = std::fs::write(stamp_file(data_dir, &live.name), now.to_string());
    Ok(Some(snap_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_names_are_valid_and_distinct() {
        for n in ["gitea", "ab", "a-very-long-instance-name-of-31ch", "x-"] {
            let t = test_name(n);
            assert!(runner::valid_name(&t), "{t}");
            assert_ne!(t, n);
        }
    }

    /// A real app called `rt-foo` must never be touched by the restore test of `foo`: its Compose
    /// project would be the same, and the clean-up removes a project's containers and volumes.
    #[tokio::test]
    async fn a_real_app_named_like_the_test_copy_is_left_alone() {
        let d =
            std::env::temp_dir().join(format!("dockwren-rt-{}", crate::auth::generate_password()));
        std::fs::create_dir_all(d.join("instances/rt-foo")).unwrap();
        std::fs::write(d.join("instances/rt-foo/keep"), "mine").unwrap();
        let t = crate::template::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("apps/custom"))
            .unwrap();
        let live = Instance {
            name: "foo".into(),
            dir: d.join("instances/foo"),
        };
        let mut lines = Vec::new();
        let r = run(&d, &live, &t, &mut |l: &str| lines.push(l.to_string())).await;
        assert_eq!(r, Ok(None));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("rt-foo") && l.contains("reserved"))
        );
        assert_eq!(
            std::fs::read_to_string(d.join("instances/rt-foo/keep")).unwrap(),
            "mine"
        );
        assert!(!root(&d).join("rt-foo").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn new_apps_cannot_take_the_names_of_test_copies() {
        for ok in ["foo", "rtfoo", "a-rt-b", "rt"] {
            assert!(runner::valid_new_name(ok), "{ok}");
        }
        for bad in ["rt-foo", "rt-", "Rt-foo", "", "a", "caddy"] {
            assert!(!runner::valid_new_name(bad), "{bad}");
        }
        // Every name the test itself uses is a valid existing name but never a valid new one.
        assert!(
            runner::valid_name(&test_name("foo")) && !runner::valid_new_name(&test_name("foo"))
        );
    }

    #[test]
    fn due_after_six_days() {
        let d =
            std::env::temp_dir().join(format!("dockwren-rt-{}", crate::auth::generate_password()));
        std::fs::create_dir_all(root(&d)).unwrap();
        assert!(due(&d, "app", 1_000_000));
        std::fs::write(stamp_file(&d, "app"), "1000000").unwrap();
        assert!(!due(&d, "app", 1_000_000 + 5 * 86_400));
        assert!(due(&d, "app", 1_000_000 + 6 * 86_400));
        let _ = std::fs::remove_dir_all(&d);
    }
}
