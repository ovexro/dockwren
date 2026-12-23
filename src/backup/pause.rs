//! Holding an app still while its files are copied.
//!
//! `tar` on a database that is being written can give a torn copy and still report success
//! (BusyBox tar does, on a live SQLite file). So the running containers are paused (the kernel
//! freezes their processes) for as long as the archive takes, and resumed on every way out. A
//! killed process runs no code, so the containers' ids are also written to a file in the instance
//! folder, locked while its owner lives: whoever finds it unlocked resumes them.
//!
//! Docker marks a paused container `unhealthy` and leaves it so until its first check after the
//! resume, one interval later. Updates, stack edits and automatic updates read that as a broken
//! app, so a backup is over only when the health checks have passed again.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::time::Duration;

use super::*;

/// File in the instance folder listing the containers that are paused right now.
const PAUSED_FILE: &str = "paused-containers";

/// How long to wait for the health checks after a resume (the longest common interval is 1 min).
const HEALTH_LIMIT: Duration = Duration::from_secs(150);

/// Containers of one app, paused until `resume` (or drop).
struct Paused<'a> {
    inst: &'a Instance,
    ids: Vec<String>,
    /// Those whose health check passed, or had not run yet, when they were paused.
    fine: Vec<String>,
    /// Locked for as long as this lives: a locked file has an owner who will resume.
    _lock: File,
    armed: bool,
}

/// Run `work` with the running containers of `inst` paused. Containers that were not running,
/// including ones somebody paused by hand, are left as they are.
pub(super) async fn while_paused<T>(
    inst: &Instance,
    log: &mut (dyn FnMut(&str) + Send),
    work: impl Future<Output = T>,
) -> Result<T, String> {
    let paused = pause(inst, log).await?;
    let out = work.await;
    if let Some(p) = paused {
        let fine = p.fine.clone();
        p.resume().await?;
        log("the app runs again");
        wait_for_health(inst, fine, log).await;
    }
    Ok(out)
}

async fn pause<'a>(
    inst: &'a Instance,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<Option<Paused<'a>>, String> {
    resume_interrupted(inst).await?;
    let marker = inst.dir.join(PAUSED_FILE);
    if marker.exists() {
        return Err(format!(
            "{} is paused by another backup that is still running",
            inst.name
        ));
    }
    let ids: Vec<String> = runner::compose(inst, &["ps", "-q", "--status", "running"])
        .await?
        .split_whitespace()
        .map(String::from)
        .collect();
    if ids.is_empty() {
        return Ok(None);
    }
    log("pausing the app while its files are copied");
    // Written and locked under another name first: it is never seen unlocked or half written.
    let new = inst.dir.join(format!("{PAUSED_FILE}.new"));
    let io = |e: std::io::Error| format!("{}: {e}", marker.display());
    let mut lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o644)
        .open(&new)
        .map_err(io)?;
    lock.try_lock()
        .map_err(|e| format!("{}: {e}", new.display()))?;
    lock.write_all(ids.join("\n").as_bytes()).map_err(io)?;
    std::fs::rename(&new, &marker).map_err(io)?;
    let fine = with_health(inst, &ids, &["healthy", "starting"]).await?;
    let paused = Paused {
        inst,
        ids,
        fine,
        _lock: lock,
        armed: true,
    };
    let out = docker_cmd(inst)
        .arg("pause")
        .args(&paused.ids)
        .output()
        .await
        .map_err(|e| format!("cannot run docker: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        paused.resume().await?;
        return Err(format!(
            "the app could not be paused, so its files were not copied: {why}"
        ));
    }
    Ok(Some(paused))
}

/// The containers of `ids` whose health is one of `states`; one without a health check is not listed.
async fn with_health(
    inst: &Instance,
    ids: &[String],
    states: &[&str],
) -> Result<Vec<String>, String> {
    let out = docker_cmd(inst)
        .args([
            "inspect",
            "-f",
            "{{.Id}} {{if .State.Health}}{{.State.Health.Status}}{{end}}",
        ])
        .args(ids)
        .output()
        .await
        .map_err(|e| format!("cannot run docker: {e}"))?;
    // A container removed meanwhile makes the command fail; the others are still listed.
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(_, health)| states.contains(health))
        .map(|(id, _)| id.to_string())
        .collect())
}

/// Wait until none of `ids` is marked unhealthy any more. The snapshot is complete already, so an
/// app that stays unhealthy is only reported.
async fn wait_for_health(
    inst: &Instance,
    mut ids: Vec<String>,
    log: &mut (dyn FnMut(&str) + Send),
) {
    let start = std::time::Instant::now();
    let mut said = false;
    while !ids.is_empty() {
        match with_health(inst, &ids, &["unhealthy", "starting"]).await {
            Ok(left) => ids = left,
            Err(e) => return log(&format!("warning: {e}")),
        }
        if ids.is_empty() {
            break;
        }
        if start.elapsed() > HEALTH_LIMIT {
            return log("warning: the app's health check has not passed again yet");
        }
        if !said {
            log("waiting for the app's health check");
            said = true;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

impl Paused<'_> {
    async fn resume(mut self) -> Result<(), String> {
        // A failure leaves the file behind, so the checker tries again.
        self.armed = false;
        unpause(self.inst, &self.ids).await?;
        let _ = std::fs::remove_file(self.inst.dir.join(PAUSED_FILE));
        Ok(())
    }
}

impl Drop for Paused<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        // Not through tokio: the runtime may be shutting down.
        let mut cmd = std::process::Command::new("docker");
        if std::env::var_os("DOCKER_CONFIG").is_none()
            && let Some(data) = self.inst.dir.parent().and_then(Path::parent)
        {
            cmd.env("DOCKER_CONFIG", data.join("docker-config"));
        }
        if cmd
            .arg("unpause")
            .args(&self.ids)
            .output()
            .is_ok_and(|o| o.status.success())
        {
            let _ = std::fs::remove_file(self.inst.dir.join(PAUSED_FILE));
        }
    }
}

/// `docker unpause`. A container that is gone or already runs (a reboot, a manual unpause) is
/// fine; only one that is still paused afterwards is an error.
async fn unpause(inst: &Instance, ids: &[String]) -> Result<(), String> {
    let out = docker_cmd(inst)
        .arg("unpause")
        .args(ids)
        .output()
        .await
        .map_err(|e| format!("cannot run docker: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let ps = docker_cmd(inst)
        .args(["ps", "-a", "-q", "--no-trunc", "--filter", "status=paused"])
        .output()
        .await
        .map_err(|e| format!("cannot run docker: {e}"))?;
    let still = String::from_utf8_lossy(&ps.stdout);
    if ps.status.success() && !still.lines().any(|l| ids.iter().any(|id| id == l)) {
        return Ok(());
    }
    Err(format!(
        "{} is still paused and could not be resumed (run: docker unpause {}): {}",
        inst.name,
        ids.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

/// Resume what an interrupted backup (a killed or restarted process) left paused. Returns how
/// many containers the file listed; 0 when there is none or its owner is still at work.
async fn resume_interrupted(inst: &Instance) -> Result<usize, String> {
    let marker = inst.dir.join(PAUSED_FILE);
    let io = |e: std::io::Error| format!("{}: {e}", marker.display());
    let mut file = match File::open(&marker) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(io(e)),
    };
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(0),
        Err(TryLockError::Error(e)) => return Err(io(e)),
    }
    // Its owner may have finished between the open and the lock: then this file is no longer there.
    let ours = file.metadata().map_err(io)?.ino();
    if std::fs::metadata(&marker).map(|m| m.ino()).ok() != Some(ours) {
        return Ok(0);
    }
    let mut text = String::new();
    file.read_to_string(&mut text).map_err(io)?;
    let ids: Vec<String> = text
        .split_whitespace()
        .filter(|id| id.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(String::from)
        .collect();
    if !ids.is_empty() {
        unpause(inst, &ids).await?;
    }
    std::fs::remove_file(&marker).map_err(io)?;
    Ok(ids.len())
}

/// The panel looks for interrupted backups when it starts and then every minute.
pub fn spawn_resume_checker(instances: PathBuf) {
    tokio::spawn(async move {
        loop {
            for e in std::fs::read_dir(&instances)
                .into_iter()
                .flatten()
                .flatten()
            {
                let inst = Instance {
                    name: e.file_name().to_string_lossy().into_owned(),
                    dir: e.path(),
                };
                match resume_interrupted(&inst).await {
                    Ok(0) => {}
                    Ok(n) => println!(
                        "{}: resumed {n} container(s) left paused by an interrupted backup",
                        inst.name
                    ),
                    Err(e) => eprintln!("backup: {e}"),
                }
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project with a service that runs and one that the test pauses by hand.
    async fn project(tag: &str) -> (PathBuf, Instance) {
        let root =
            std::env::temp_dir().join(format!("dockwren-bak-{}", crate::auth::generate_password()));
        let name = format!("{tag}{}", std::process::id());
        let inst = Instance {
            name: name.clone(),
            dir: root.join("instances").join(&name),
        };
        std::fs::create_dir_all(inst.dir.join("data")).unwrap();
        std::fs::write(inst.dir.join("data/f"), "x").unwrap();
        std::fs::write(inst.dir.join("compose.yaml"), COMPOSE).unwrap();
        std::fs::write(inst.dir.join(".env"), "").unwrap();
        runner::compose(&inst, &["up", "-d", "--wait"])
            .await
            .unwrap();
        (root, inst)
    }

    const COMPOSE: &str = "services:\n  stack:\n    image: alpine:3\n    command: [\"sleep\", \"600\"]\n    volumes: [\"./data:/d\"]\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n      interval: 3s\n  held:\n    image: alpine:3\n    command: [\"sleep\", \"600\"]\n";

    async fn is_paused(inst: &Instance, service: &str) -> bool {
        let id = runner::compose(inst, &["ps", "-a", "-q", service])
            .await
            .unwrap();
        let out = docker_cmd(inst)
            .args(["inspect", "-f", "{{.State.Paused}}", id.trim()])
            .output()
            .await
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim() == "true"
    }

    async fn health(inst: &Instance) -> String {
        let id = runner::compose(inst, &["ps", "-a", "-q", "stack"])
            .await
            .unwrap();
        let out = docker_cmd(inst)
            .args(["inspect", "-f", "{{.State.Health.Status}}", id.trim()])
            .output()
            .await
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    async fn clean(root: PathBuf, inst: &Instance) {
        let _ = runner::compose(inst, &["unpause"]).await;
        let _ = runner::compose(inst, &["down", "-v", "-t", "0"]).await;
        let _ = std::process::Command::new("docker")
            .args(["run", "--rm", "-v"])
            .arg(format!("{}:/d", root.display()))
            .args(["alpine:3", "rm", "-rf", "/d/instances", "/d/backups"])
            .output();
        let _ = std::fs::remove_dir_all(&root);
    }

    fn now() -> String {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        format!("{}.{:09}", t.as_secs(), t.subsec_nanos())
    }

    /// Real Docker: a snapshot pauses what runs while it copies the files, resumes it, returns only
    /// when its health check passes again, and leaves a container somebody paused by hand alone.
    #[tokio::test]
    async fn a_snapshot_pauses_the_app_while_it_copies_and_resumes_it() {
        // Parsed before anything is started: a failure here must leave no containers behind.
        let manifest = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("apps/custom/manifest.toml"),
        )
        .unwrap();
        let t = crate::template::parse(&manifest, COMPOSE).unwrap();
        let (root, inst) = project("pz").await;
        let mut l = |_: &str| {};
        let run = async {
            runner::compose(&inst, &["pause", "held"]).await?;
            let since = now();
            snapshot(&root.join("backups"), &inst, &t, &mut l).await?;
            let out = docker_cmd(&inst)
                .args(["events", "--since", &since, "--until", &now()])
                .arg("--filter")
                .arg(format!(
                    "label=com.docker.compose.project={}",
                    runner::project_name(&inst)
                ))
                .args(["--filter", "event=pause", "--filter", "event=unpause"])
                .args([
                    "--format",
                    "{{.Action}} {{index .Actor.Attributes \"com.docker.compose.service\"}}",
                ])
                .output()
                .await
                .map_err(|e| e.to_string())?;
            let events = String::from_utf8_lossy(&out.stdout).into_owned();
            let paused = (
                is_paused(&inst, "stack").await,
                is_paused(&inst, "held").await,
            );
            let left = inst.dir.join(PAUSED_FILE).exists();
            Ok::<_, String>((events, paused, left, health(&inst).await))
        }
        .await;
        clean(root, &inst).await;
        let (events, paused, marker, health) = run.unwrap();
        assert_eq!(events, "pause stack\nunpause stack\n");
        assert_eq!(paused, (false, true));
        assert!(!marker);
        assert_eq!(health, "healthy");
    }

    /// Real Docker: a live owner is left alone, a dropped one resumes at once, and what a killed
    /// process left paused is resumed by the next look.
    #[tokio::test]
    async fn an_interrupted_pause_is_resumed() {
        let (root, inst) = project("pk").await;
        let mut l = |_: &str| {};
        let run = async {
            let live = pause(&inst, &mut l).await?.ok_or("nothing paused")?;
            let while_live = (
                resume_interrupted(&inst).await?,
                pause(&inst, &mut l).await.is_err(),
                is_paused(&inst, "stack").await,
            );
            drop(live);
            let after_drop = (
                is_paused(&inst, "stack").await,
                inst.dir.join(PAUSED_FILE).exists(),
            );
            let mut killed = pause(&inst, &mut l).await?.ok_or("nothing paused")?;
            // What a killed process leaves: the lock is gone, the containers stay paused.
            killed.armed = false;
            drop(killed);
            let left = is_paused(&inst, "stack").await;
            let found = resume_interrupted(&inst).await?;
            let after = (
                is_paused(&inst, "stack").await,
                inst.dir.join(PAUSED_FILE).exists(),
            );
            Ok::<_, String>((while_live, after_drop, left, found, after))
        }
        .await;
        clean(root, &inst).await;
        let (while_live, after_drop, left, found, after) = run.unwrap();
        assert_eq!(while_live, (0, true, true));
        assert_eq!(after_drop, (false, false));
        assert!(left);
        assert_eq!(found, 2);
        assert_eq!(after, (false, false));
    }
}
