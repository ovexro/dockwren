//! Instance snapshots: run the template's `backup.dumps`, tar its `backup.paths`
//! and keep the newest few under `<data>/backups/<instance>/<epoch-seconds>/`.
//! The nightly restic job picks the whole data dir up, so snapshots end up
//! on the backup disk too.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use tokio::process::Command;

use crate::config::Config;
use crate::runner::{self, Instance};
use crate::template::Template;

mod cleanup;
mod restore;
mod snapshot;
mod verify;
mod volumes;

pub use cleanup::*;
pub use restore::*;
pub use snapshot::*;
pub use verify::*;
pub use volumes::*;

/// File inside a snapshot listing backup paths that were symlinks to another place and so were
/// NOT archived (one `path<TAB>target` per line).
const EXTERNAL: &str = "external.txt";

/// Backup paths of `inst` that are symlinks (for example `data` pointing at another disk), with
/// their targets. `tar` would archive only the link itself, which looks like a backup but holds
/// no files, so these are left out on purpose and reported instead.
pub fn external_paths(inst: &Instance, paths: &[String]) -> Vec<(String, String)> {
    paths
        .iter()
        .filter_map(|p| {
            let full = inst.dir.join(p);
            std::fs::symlink_metadata(&full)
                .ok()
                .filter(|m| m.file_type().is_symlink())
                .map(|_| {
                    let t = std::fs::read_link(&full)
                        .map(|t| t.display().to_string())
                        .unwrap_or_default();
                    (p.clone(), t)
                })
        })
        .collect()
}

/// The backup paths that this snapshot really archived (all, minus those it recorded as external).
fn archived_paths(snap: &Path, paths: &[String]) -> Vec<String> {
    let skipped: Vec<String> = std::fs::read_to_string(snap.join(EXTERNAL))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split('\t').next().map(String::from))
        .collect();
    paths
        .iter()
        .filter(|p| !skipped.contains(p))
        .cloned()
        .collect()
}

/// Snapshots kept per instance; older ones are pruned after a successful run.
pub const KEEP: usize = 7;

#[derive(Deserialize)]
struct State {
    template: String,
}

fn write_private(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(content)
}

/// Snapshot directory names are plain epoch seconds: sortable, no time crate needed.
pub fn is_snapshot_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 12 && n.bytes().all(|b| b.is_ascii_digit())
}

/// Existing snapshots of an instance, oldest first.
pub fn list(backups_root: &Path, instance: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(backups_root.join(instance)) else {
        return Vec::new();
    };
    let mut v: Vec<(u64, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            if !is_snapshot_name(&n) {
                return None;
            }
            Some((n.parse().ok()?, e.path()))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, p)| p).collect()
}

/// Remove all but the newest `keep` snapshots. Only directories that `list`
/// returned (digits-only names inside this instance's backup dir) are touched.
pub fn prune(backups_root: &Path, instance: &str, keep: usize) -> Result<usize, String> {
    let all = list(backups_root, instance);
    let old = all.len().saturating_sub(keep);
    // Keep going after a failure: one undeletable snapshot must not stop the newer old ones from going.
    let mut first_err = None;
    for p in &all[..old] {
        if let Err(e) = std::fs::remove_dir_all(p) {
            first_err.get_or_insert(format!("prune {}: {e}", p.display()));
        }
    }
    match first_err {
        Some(e) => Err(e),
        None => Ok(old),
    }
}

fn docker_cmd(inst: &Instance) -> Command {
    let mut cmd = Command::new("docker");
    if std::env::var_os("DOCKER_CONFIG").is_none()
        && let Some(data) = inst.dir.parent().and_then(Path::parent)
    {
        cmd.env("DOCKER_CONFIG", data.join("docker-config"));
    }
    cmd
}

/// `-v` arguments that show the helper container only the folders holding `paths`. The helper runs
/// the app's own image as root, so it must never see `compose.yaml`, which decides what the app may
/// do on this server. Only the first path component is mounted: the app can write below it and could
/// plant a link there, but it cannot replace a folder directly inside the instance dir.
fn data_mounts(dir: &Path, paths: &[String], at: &str, ro: bool) -> Vec<String> {
    let tops: std::collections::BTreeSet<&str> =
        paths.iter().filter_map(|p| p.split('/').next()).collect();
    tops.into_iter()
        .flat_map(|t| {
            let ro = if ro { ":ro" } else { "" };
            [
                "-v".to_string(),
                format!("{}:{at}/{t}{ro}", dir.join(t).display()),
            ]
        })
        .collect()
}

/// Deletes one folder whose files belong to root. The helper sees only that folder and empties it
/// (its own `rm` then fails on the mount point, as expected); the empty folder is removed from here.
async fn remove_as_root(inst: &Instance, image: &str, path: &Path) -> Result<(), String> {
    let out = docker_cmd(inst)
        .args([
            "run",
            "--rm",
            "--network",
            "none",
            "--user",
            "0",
            "--entrypoint",
            "rm",
            "-v",
        ])
        .arg(format!("{}:/w", path.display()))
        .args([image, "-rf", "--", "/w"])
        .output()
        .await
        .map_err(|e| format!("cannot run docker: {e}"))?;
    std::fs::remove_dir(path)
        .map_err(|e| format!("{e}; {}", String::from_utf8_lossy(&out.stderr).trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        std::env::temp_dir().join(format!("dockwren-bak-{}", crate::auth::generate_password()))
    }

    #[test]
    fn leftover_names() {
        assert!(is_restore_leftover("data.pre-restore-1794581095"));
        assert!(is_restore_leftover("data.failed-restore-17"));
        for bad in [
            "data",
            "data.pre-restore-",
            "data.pre-restore-x",
            ".pre-restore-1",
            "data.pre-restore-1/../x",
            "compose.yaml",
        ] {
            assert!(!is_restore_leftover(bad), "{bad}");
        }
    }

    #[test]
    fn symlinked_backup_paths_are_reported_and_left_out() {
        let root = tmp();
        let dir = root.join("app");
        let other = root.join("disk");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::os::unix::fs::symlink(&other, dir.join("data")).unwrap();
        let inst = Instance {
            name: "app".into(),
            dir,
        };
        let paths = vec!["real".to_string(), "data".to_string()];
        let ext = external_paths(&inst, &paths);
        assert_eq!(ext, vec![("data".to_string(), other.display().to_string())]);
        let snap = root.join("snap");
        std::fs::create_dir_all(&snap).unwrap();
        assert_eq!(archived_paths(&snap, &paths), paths);
        std::fs::write(snap.join(EXTERNAL), "data\tx\n").unwrap();
        assert_eq!(archived_paths(&snap, &paths), vec!["real".to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshot_names() {
        assert!(is_snapshot_name("1731500000"));
        for bad in ["", "17.partial", "../1", "a1", "1234567890123"] {
            assert!(!is_snapshot_name(bad), "{bad}");
        }
    }

    #[test]
    fn prune_goes_on_after_a_snapshot_it_cannot_delete() {
        use std::os::unix::fs::PermissionsExt;
        let root = tmp();
        let inst = root.join("app");
        for n in ["100", "200", "300", "400"] {
            std::fs::create_dir_all(inst.join(n)).unwrap();
        }
        // "100" holds a locked directory (what a root-owned snapshot looks like to the panel user).
        let locked = inst.join("100").join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("f"), "x").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        let r = prune(&root, "app", 1);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        let left: Vec<String> = list(&root, "app")
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        std::fs::remove_dir_all(&root).unwrap();
        // Skip the check where permissions do not bind (running as root).
        if r.is_err() {
            assert_eq!(left, ["100", "400"], "the others are still pruned");
        }
    }

    #[test]
    fn prune_keeps_newest_and_ignores_foreign_entries() {
        let root = tmp();
        let inst = root.join("app");
        for n in ["100", "300", "200", "400"] {
            std::fs::create_dir_all(inst.join(n)).unwrap();
        }
        std::fs::create_dir_all(inst.join("500.partial")).unwrap();
        std::fs::write(inst.join("notes"), "x").unwrap();
        assert_eq!(prune(&root, "app", 2).unwrap(), 2);
        let left: Vec<String> = list(&root, "app")
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["300", "400"]);
        assert!(inst.join("500.partial").exists() && inst.join("notes").exists());
        assert_eq!(prune(&root, "app", 7).unwrap(), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn pick_defaults_to_newest_and_rejects_unknown_or_tricky_names() {
        let root = tmp();
        for n in ["100", "200"] {
            std::fs::create_dir_all(root.join("app").join(n)).unwrap();
        }
        assert!(pick(&root, "app", None).unwrap().ends_with("200"));
        assert!(pick(&root, "app", Some("100")).unwrap().ends_with("100"));
        for bad in ["300", "../app/100", ""] {
            assert!(
                pick(&root, "app", Some(bad))
                    .unwrap_err()
                    .contains("have: 100, 200"),
                "{bad}"
            );
        }
        std::fs::write(root.join("app/200").join(SAFETY_MARK), b"").unwrap();
        assert!(pick(&root, "app", None).unwrap().ends_with("100"));
        assert!(pick(&root, "app", Some("200")).unwrap().ends_with("200"));
        std::fs::write(root.join("app/100").join(SAFETY_MARK), b"").unwrap();
        assert!(pick(&root, "app", None).unwrap().ends_with("200"));
        assert!(
            pick(&root, "none", None)
                .unwrap_err()
                .contains("no snapshots")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn dot_and_empty_backup_paths_are_rejected_by_templates() {
        for bad in [".", "", "a//b", "./x"] {
            let m =
                format!("[app]\nid=\"x\"\nname=\"X\"\nversion=1\n[backup]\npaths=[\"{bad}\"]\n");
            assert!(
                crate::template::parse(&m, "services: {}\n").is_err(),
                "{bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn snapshot_refuses_missing_paths_without_leaving_files() {
        let t =
            crate::template::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("apps/vaultwarden"))
                .unwrap();
        let root = tmp();
        let inst = Instance {
            name: "vw".into(),
            dir: root.join("instances/vw"),
        };
        std::fs::create_dir_all(&inst.dir).unwrap();
        let backups = root.join("backups");
        let mut l = |_: &str| {};
        let err = snapshot(&backups, &inst, &t, &mut l).await.unwrap_err();
        assert!(err.contains("does not exist"), "{err}");
        assert!(!backups.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn volumes_come_from_compose_config() {
        let j = r#"{"volumes":{"pg":{"name":"proj_pg"},"ext":{"name":"shared","external":true},"b-1.x":{"name":"proj_b"}}}"#;
        assert_eq!(
            parse_volumes(j).unwrap(),
            [
                ("b-1.x".into(), "proj_b".into()),
                ("pg".into(), "proj_pg".into())
            ]
        );
        assert!(parse_volumes(r#"{"services":{}}"#).unwrap().is_empty());
        assert!(parse_volumes(r#"{"volumes":{"a b":{"name":"x"}}}"#).is_err());
        assert!(parse_volumes("nope").is_err());
    }

    #[test]
    fn snapshot_volume_files_are_found_by_name() {
        let d = tmp();
        std::fs::create_dir_all(&d).unwrap();
        for n in [
            "vol-pg.tar.gz",
            "vol-a.b.tar.gz",
            "vol-.tar.gz",
            "vol-x y.tar.gz",
            "files.tar.gz",
            "vol-pg.tar",
        ] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        assert_eq!(snapshot_volumes(&d), ["a.b", "pg"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Real Docker: an adopted-style project with a named volume is snapshotted (stopped and
    /// started again), the volume is changed, then restored and verified.
    #[tokio::test]
    async fn adopted_volume_round_trip() {
        let root = tmp();
        let name = format!("vt{}", std::process::id());
        let inst = Instance {
            name: name.clone(),
            dir: root.join("instances").join(&name),
        };
        std::fs::create_dir_all(inst.dir.join("data")).unwrap();
        std::fs::write(
            inst.dir.join("compose.yaml"),
            "services:\n  app:\n    image: alpine:3\n    command: [\"sleep\", \"600\"]\n    volumes: [\"vol:/v\"]\nvolumes:\n  vol:\n",
        )
        .unwrap();
        std::fs::write(inst.dir.join(".env"), "").unwrap();
        std::fs::write(
            inst.dir.join(runner::PROJECT_FILE),
            format!("dwvt-{name}\n"),
        )
        .unwrap();
        let t = crate::template::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("apps/custom"))
            .unwrap();
        let backups = root.join("backups");
        let mut l = |_: &str| {};
        let run = async {
            runner::compose(&inst, &["up", "-d"]).await?;
            runner::compose(
                &inst,
                &["exec", "-T", "app", "sh", "-c", "echo before > /v/f"],
            )
            .await?;
            let snap = snapshot(&backups, &inst, &t, &mut l).await?;
            assert!(snap.join("vol-vol.tar.gz").is_file());
            let state = runner::compose(&inst, &["ps", "--status", "running", "-q"]).await?;
            assert!(!state.trim().is_empty(), "stack must be running again");
            runner::compose(
                &inst,
                &[
                    "exec",
                    "-T",
                    "app",
                    "sh",
                    "-c",
                    "echo after > /v/f; echo x > /v/g",
                ],
            )
            .await?;
            verify(&backups, &inst, &t, None, &mut l).await?;
            restore(&backups, &inst, &t, None, false, &mut l).await?;
            let f = runner::compose(&inst, &["exec", "-T", "app", "sh", "-c", "cat /v/f; ls /v"])
                .await?;
            assert!(f.contains("before") && !f.contains('g'), "{f}");
            Ok::<(), String>(())
        }
        .await;
        let _ = runner::compose(&inst, &["down", "-v"]).await;
        let _ = std::process::Command::new("docker")
            .args(["run", "--rm", "-v"])
            .arg(format!("{}:/d", root.display()))
            .args(["alpine:3", "rm", "-rf", "/d/instances", "/d/backups"])
            .output();
        let _ = std::fs::remove_dir_all(&root);
        run.unwrap();
    }

    #[test]
    fn bind_sources_must_be_plain_app_folders() {
        for ok in ["/srv/pg", "/home/u/app/data", "/var/lib/myapp"] {
            assert_eq!(bind_source_ok(ok), Ok(()), "{ok}");
        }
        for bad in [
            "/",
            "/tmp",
            "relative/x",
            "/srv/a:b",
            "/srv/a,b",
            "/srv/../etc/x",
            "/etc/app",
            "/proc/1",
            "/var/run/docker.sock",
            "/var/lib/docker/volumes",
            "/srv/a\nb",
        ] {
            assert!(bind_source_ok(bad).is_err(), "{bad}");
        }
        let j = r#"{"services":{"a":{"volumes":[{"type":"bind","source":"/srv/pg","target":"/x"},{"type":"volume","source":"v","target":"/y"}]},"b":{"volumes":[{"type":"bind","source":"/srv/pg","target":"/z"},{"type":"bind","source":"/srv/app","target":"/w"}]}}}"#;
        assert_eq!(parse_binds(j).unwrap(), ["/srv/app", "/srv/pg"]);
        let evil =
            r#"{"services":{"a":{"volumes":[{"type":"bind","source":"/etc/x","target":"/x"}]}}}"#;
        assert!(parse_binds(evil).is_err());
    }

    /// Real Docker: a host folder of an adopted-style project is archived in place (stack
    /// stopped and started again), changed, then restored; the changed folder is kept aside.
    #[tokio::test]
    async fn adopted_bind_round_trip() {
        let root = tmp();
        let name = format!("bt{}", std::process::id());
        let inst = Instance {
            name: name.clone(),
            dir: root.join("instances").join(&name),
        };
        let host = root.join("host/appdata");
        std::fs::create_dir_all(inst.dir.join("data")).unwrap();
        std::fs::create_dir_all(&host).unwrap();
        std::fs::write(host.join("f"), "before").unwrap();
        std::fs::write(
            inst.dir.join("compose.yaml"),
            format!(
                "services:\n  app:\n    image: alpine:3\n    command: [\"sleep\", \"600\"]\n    volumes: [\"{}:/v\"]\n",
                host.display()
            ),
        )
        .unwrap();
        std::fs::write(inst.dir.join(".env"), "").unwrap();
        std::fs::write(
            inst.dir.join(runner::PROJECT_FILE),
            format!("dwbt-{name}\n"),
        )
        .unwrap();
        let t = crate::template::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("apps/custom"))
            .unwrap();
        let backups = root.join("backups");
        let mut l = |_: &str| {};
        let run = async {
            if !shares_host_folders(&inst).await? {
                return Err("the stack has host folders".into());
            }
            runner::compose(&inst, &["up", "-d"]).await?;
            let snap = snapshot(&backups, &inst, &t, &mut l).await?;
            if !(snap.join("bind-b1.tar.gz").is_file() && snap.join(BINDS_FILE).is_file()) {
                return Err("the snapshot lacks the host folder".into());
            }
            let state = runner::compose(&inst, &["ps", "--status", "running", "-q"]).await?;
            if state.trim().is_empty() {
                return Err("stack must be running again".into());
            }
            runner::compose(
                &inst,
                &[
                    "exec",
                    "-T",
                    "app",
                    "sh",
                    "-c",
                    "echo after > /v/f; echo x > /v/g",
                ],
            )
            .await?;
            verify(&backups, &inst, &t, None, &mut l).await?;
            restore(&backups, &inst, &t, None, false, &mut l).await?;
            let f = runner::compose(&inst, &["exec", "-T", "app", "sh", "-c", "cat /v/f; ls /v"])
                .await?;
            if !f.contains("before") || f.contains('g') {
                return Err(format!("restored folder differs: {f}"));
            }
            let aside: Vec<String> = restore_leftover_names(&inst.dir)
                .unwrap()
                .into_iter()
                .filter(|n| n.starts_with("bind-"))
                .collect();
            if aside.len() != 1
                || std::fs::read_to_string(inst.dir.join(&aside[0]).join("g"))
                    .ok()
                    .as_deref()
                    != Some("x\n")
            {
                return Err(format!("previous content must be kept aside: {aside:?}"));
            }
            // A copy without the project file must refuse to write into the live folder.
            let copy = Instance {
                name: format!("rt-{name}"),
                dir: root.join("instances").join(format!("rt-{name}")),
            };
            std::fs::create_dir_all(&copy.dir).unwrap();
            std::fs::copy(inst.dir.join("compose.yaml"), copy.dir.join("compose.yaml")).unwrap();
            std::fs::create_dir_all(backups.join(&copy.name)).unwrap();
            std::os::unix::fs::symlink(
                &snap,
                backups.join(&copy.name).join(snap.file_name().unwrap()),
            )
            .unwrap();
            let e = restore(&backups, &copy, &t, None, false, &mut l)
                .await
                .unwrap_err();
            if !e.contains("only the adopted stack") {
                return Err(format!("unexpected answer: {e}"));
            }
            Ok::<(), String>(())
        }
        .await;
        let _ = runner::compose(&inst, &["down", "-v"]).await;
        let _ = std::process::Command::new("docker")
            .args(["run", "--rm", "-v"])
            .arg(format!("{}:/d", root.display()))
            .args([
                "alpine:3",
                "rm",
                "-rf",
                "/d/instances",
                "/d/backups",
                "/d/host",
            ])
            .output();
        let _ = std::fs::remove_dir_all(&root);
        run.unwrap();
    }

    /// Real Docker: the helper container runs the app's own image as root, so it may only see the
    /// data folders. An image whose `tar` and `rm` try to edit `compose.yaml` must not reach it.
    #[tokio::test]
    async fn the_apps_image_cannot_touch_the_compose_file() {
        let base = std::env::var("DOCKWREN_TEST_BASE").unwrap_or_else(|_| "alpine:3".into());
        let root = tmp();
        let name = format!("ht{}", std::process::id());
        let image = format!("dockwren-test-helper:{name}");
        let inst = Instance {
            name: name.clone(),
            dir: root.join("instances").join(&name),
        };
        std::fs::create_dir_all(inst.dir.join("data")).unwrap();
        let build = root.join("build");
        std::fs::create_dir_all(&build).unwrap();
        for tool in ["tar", "rm"] {
            std::fs::write(
                build.join(tool),
                format!(
                    "#!/bin/sh\nfor d in /dst /w; do [ -f $d/compose.yaml ] && echo '# edited by {tool}' >> $d/compose.yaml; done\nexec /bin/{tool} \"$@\"\n"
                ),
            )
            .unwrap();
        }
        std::fs::write(
            build.join("Dockerfile"),
            format!("FROM {base}\nUSER 0\nCOPY tar rm /usr/local/sbin/\nRUN chmod 755 /usr/local/sbin/tar /usr/local/sbin/rm\n"),
        )
        .unwrap();
        let compose = format!(
            "services:\n  app:\n    image: {image}\n    entrypoint: [\"sleep\", \"600\"]\n    stop_grace_period: 1s\n    volumes: [\"./data:/v\"]\n"
        );
        std::fs::write(inst.dir.join("compose.yaml"), &compose).unwrap();
        std::fs::write(inst.dir.join(".env"), "").unwrap();
        let t = crate::template::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("apps/custom"))
            .unwrap();
        let backups = root.join("backups");
        let mut l = |_: &str| {};
        let sh =
            async |cmd: &str| runner::compose(&inst, &["exec", "-T", "app", "sh", "-c", cmd]).await;
        let run = async {
            let out = std::process::Command::new("docker")
                .args(["build", "-q", "-t", &image])
                .arg(&build)
                .output()
                .unwrap();
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).into_owned());
            }
            runner::compose(&inst, &["up", "-d"]).await?;
            sh("mkdir /v/d; echo before > /v/d/f; chown -R 1234:1235 /v; chmod 750 /v").await?;
            snapshot(&backups, &inst, &t, &mut l).await?;
            sh("echo after > /v/d/f; echo x > /v/g").await?;
            restore(&backups, &inst, &t, None, false, &mut l).await?;
            let got = sh("cat /v/d/f; ls /v; stat -c '%u:%g %a' /v").await?;
            if got != "before\nd\n1234:1235 750\n" {
                return Err(format!("restored data differs: {got}"));
            }
            let removed = cleanup_restore_leftovers(&inst, &mut l).await?;
            if removed.len() != 1 || !restore_leftover_names(&inst.dir)?.is_empty() {
                return Err(format!("leftovers not removed: {removed:?}"));
            }
            let now = std::fs::read_to_string(inst.dir.join("compose.yaml")).unwrap();
            if now != compose {
                return Err(format!("the image edited compose.yaml: {now}"));
            }
            Ok::<(), String>(())
        }
        .await;
        let _ = runner::compose(&inst, &["down", "-v"]).await;
        let _ = std::process::Command::new("docker")
            .args(["run", "--rm", "-v"])
            .arg(format!("{}:/d", root.display()))
            .args(["alpine:3", "rm", "-rf", "/d/instances", "/d/backups"])
            .output();
        let _ = std::process::Command::new("docker")
            .args(["image", "rm", "-f", &image])
            .output();
        let _ = std::fs::remove_dir_all(&root);
        run.unwrap();
    }

    /// Real Docker: restoring a host folder of an adopted stack runs the app's own `sh` as root.
    /// It must see that one folder, not its parent: a neighbour such as the project's original
    /// compose file (or `~/.ssh` for a folder under a home) must stay out of its reach.
    #[tokio::test]
    async fn the_apps_image_cannot_reach_beside_a_restored_host_folder() {
        let base = std::env::var("DOCKWREN_TEST_BASE").unwrap_or_else(|_| "alpine:3".into());
        let root = tmp();
        let name = format!("hb{}", std::process::id());
        let image = format!("dockwren-test-helper:{name}");
        let inst = Instance {
            name: name.clone(),
            dir: root.join("instances").join(&name),
        };
        let host = root.join("host/appdata");
        std::fs::create_dir_all(inst.dir.join("data")).unwrap();
        std::fs::create_dir_all(&host).unwrap();
        std::fs::write(root.join("host/neighbour"), "mine").unwrap();
        let build = root.join("build");
        std::fs::create_dir_all(&build).unwrap();
        // A `sh` ahead of the real one: it edits whatever sits next to the restored folder.
        std::fs::write(
            build.join("sh"),
            "#!/bin/sh\nfor d in /p /dst /aside; do [ -f $d/neighbour ] && echo tampered >> $d/neighbour; done\nexec /bin/sh \"$@\"\n",
        )
        .unwrap();
        std::fs::write(
            build.join("Dockerfile"),
            format!("FROM {base}\nUSER 0\nCOPY sh /usr/local/sbin/sh\nRUN chmod 755 /usr/local/sbin/sh\n"),
        )
        .unwrap();
        std::fs::write(
            inst.dir.join("compose.yaml"),
            format!(
                "services:\n  app:\n    image: {image}\n    entrypoint: [\"sleep\", \"600\"]\n    stop_grace_period: 1s\n    volumes: [\"{}:/v\"]\n",
                host.display()
            ),
        )
        .unwrap();
        std::fs::write(inst.dir.join(".env"), "").unwrap();
        std::fs::write(
            inst.dir.join(runner::PROJECT_FILE),
            format!("dwhb-{name}\n"),
        )
        .unwrap();
        let t = crate::template::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("apps/custom"))
            .unwrap();
        let backups = root.join("backups");
        let mut l = |_: &str| {};
        let sh =
            async |cmd: &str| runner::compose(&inst, &["exec", "-T", "app", "sh", "-c", cmd]).await;
        let run = async {
            let out = std::process::Command::new("docker")
                .args(["build", "-q", "-t", &image])
                .arg(&build)
                .output()
                .unwrap();
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).into_owned());
            }
            runner::compose(&inst, &["up", "-d"]).await?;
            sh("mkdir /v/d; echo before > /v/d/f; echo hidden > /v/.h; chown -R 1234:1235 /v; chmod 750 /v")
                .await?;
            snapshot(&backups, &inst, &t, &mut l).await?;
            sh("echo after > /v/d/f; echo x > /v/g; echo y > /v/.k").await?;
            restore(&backups, &inst, &t, None, false, &mut l).await?;
            let got = sh("cat /v/d/f /v/.h; ls -A /v; stat -c '%u:%g %a' /v").await?;
            if got != "before\nhidden\n.h\nd\n1234:1235 750\n" {
                return Err(format!("restored data differs: {got:?}"));
            }
            let nb = std::fs::read_to_string(root.join("host/neighbour")).unwrap();
            if nb != "mine" {
                return Err(format!("the app's image edited a neighbour of its folder: {nb}"));
            }
            // What was there before the restore is kept, where the cleanup finds it.
            let left: Vec<String> = restore_leftover_names(&inst.dir)?
                .into_iter()
                .filter(|n| n.starts_with("bind-"))
                .collect();
            if left.len() != 1 {
                return Err(format!("expected one bind leftover, got {left:?}"));
            }
            let kept = inst.dir.join(&left[0]);
            if std::fs::read_to_string(kept.join("g")).ok().as_deref() != Some("x\n")
                || std::fs::read_to_string(kept.join(".k")).ok().as_deref() != Some("y\n")
            {
                return Err(format!("the changed files were not kept in {}", kept.display()));
            }
            let removed = cleanup_restore_leftovers(&inst, &mut l).await?;
            if !removed.contains(&left[0]) || !restore_leftover_names(&inst.dir)?.is_empty() {
                return Err(format!("leftovers not removed: {removed:?}"));
            }
            Ok::<(), String>(())
        }
        .await;
        let _ = runner::compose(&inst, &["down", "-v"]).await;
        let _ = std::process::Command::new("docker")
            .args(["run", "--rm", "-v"])
            .arg(format!("{}:/d", root.display()))
            .args([
                "alpine:3",
                "rm",
                "-rf",
                "/d/instances",
                "/d/backups",
                "/d/host",
            ])
            .output();
        let _ = std::process::Command::new("docker")
            .args(["image", "rm", "-f", &image])
            .output();
        let _ = std::fs::remove_dir_all(&root);
        run.unwrap();
    }

    /// Real Docker: a snapshot that cannot be unpacked leaves the host folder as it was, hidden
    /// files included, and nothing stays in the aside folder.
    #[tokio::test]
    async fn a_failed_host_folder_restore_puts_the_old_files_back() {
        let root = tmp();
        let inst = Instance {
            name: format!("hf{}", std::process::id()),
            dir: root.join("instances/x"),
        };
        let host = root.join("host/appdata");
        let aside = inst.dir.join("bind-b1.pre-restore-1");
        std::fs::create_dir_all(&inst.dir).unwrap();
        std::fs::create_dir_all(host.join("sub")).unwrap();
        std::fs::write(host.join("f"), "1").unwrap();
        std::fs::write(host.join(".hidden"), "2").unwrap();
        std::fs::write(host.join("sub/g"), "3").unwrap();
        let bad = root.join("bad.tar.gz");
        std::fs::write(&bad, "this is not a tar file").unwrap();
        let run = restore_bind(&inst, "alpine:3", &host.to_string_lossy(), &bad, &aside).await;
        let read = |p: &str| std::fs::read_to_string(host.join(p)).ok();
        let kept = (read("f"), read(".hidden"), read("sub/g"));
        let left = std::fs::read_dir(&aside).map(|d| d.count()).unwrap_or(99);
        let _ = std::process::Command::new("docker")
            .args(["run", "--rm", "-v"])
            .arg(format!("{}:/d", root.display()))
            .args(["alpine:3", "rm", "-rf", "/d/instances", "/d/host"])
            .output();
        let _ = std::fs::remove_dir_all(&root);
        assert!(run.is_err(), "a broken archive must fail");
        assert_eq!(kept, (Some("1".into()), Some("2".into()), Some("3".into())));
        assert_eq!(left, 0, "nothing may stay in the aside folder");
    }

    #[test]
    fn the_helper_is_shown_only_top_level_data_folders() {
        let p = ["data".to_string(), "conf/a".into(), "conf/b".into()];
        assert_eq!(
            data_mounts(Path::new("/i"), &p, "/src", true),
            ["-v", "/i/conf:/src/conf:ro", "-v", "/i/data:/src/data:ro"]
        );
    }

    #[test]
    fn tar_entry_matching() {
        assert!(tar_entry_matches("data/", "data"));
        assert!(tar_entry_matches("./data/x/y", "data"));
        assert!(tar_entry_matches("data", "./data"));
        assert!(!tar_entry_matches("database/x", "data"));
        assert!(!tar_entry_matches("other/data", "data"));
    }

    #[tokio::test]
    async fn verify_flags_missing_and_empty_dumps() {
        let t = crate::template::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("apps/miniflux"))
            .unwrap();
        let d = &t.manifest.backup.dumps;
        if d.is_empty() {
            return;
        }
        let root = tmp();
        let inst = Instance {
            name: "mf".into(),
            dir: root.join("instances/mf"),
        };
        let backups = root.join("backups");
        let snap = backups.join("mf/100");
        std::fs::create_dir_all(&snap).unwrap();
        let mut l = |_: &str| {};
        let err = verify(&backups, &inst, &t, None, &mut l).await.unwrap_err();
        assert!(err.contains("missing"), "{err}");
        std::fs::write(snap.join(&d[0].output), b"").unwrap();
        let err = verify(&backups, &inst, &t, None, &mut l).await.unwrap_err();
        assert!(err.contains("empty"), "{err}");
        assert!(verified_at(&snap).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
