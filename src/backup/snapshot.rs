//! Taking snapshots.

use super::*;

/// Take one snapshot of `inst` described by `t`. Returns the snapshot directory.
pub async fn snapshot(
    backups_root: &Path,
    inst: &Instance,
    t: &Template,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<PathBuf, String> {
    snapshot_keep(backups_root, inst, t, log, KEEP).await
}

/// `snapshot` with an explicit number of snapshots to keep afterwards.
pub async fn snapshot_keep(
    backups_root: &Path,
    inst: &Instance,
    t: &Template,
    log: &mut (dyn FnMut(&str) + Send),
    keep: usize,
) -> Result<PathBuf, String> {
    snapshot_with(backups_root, inst, t, log, keep, &[]).await
}

/// `snapshot_keep`, where the folders in `new_paths` may be missing: a template update that adds a
/// backup folder takes its snapshot before the new folder exists, and there is nothing in it to keep.
/// Any other missing folder is still an error.
pub async fn snapshot_with(
    backups_root: &Path,
    inst: &Instance,
    t: &Template,
    log: &mut (dyn FnMut(&str) + Send),
    keep: usize,
    new_paths: &[String],
) -> Result<PathBuf, String> {
    let b = &t.manifest.backup;
    if b.paths.is_empty() && b.dumps.is_empty() {
        return Err("this app declares nothing to back up".into());
    }
    crate::repair::before_containers_change(inst, log).await?;
    let mut wanted: Vec<String> = Vec::new();
    let mut not_yet: Vec<String> = Vec::new();
    for p in &b.paths {
        if new_paths.contains(p) && !inst.dir.join(p).exists() {
            log(&format!(
                "{p} is new in this version and does not exist yet: not in the snapshot"
            ));
            not_yet.push(p.clone());
            continue;
        }
        wanted.push(p.clone());
    }
    for p in &wanted {
        if !inst.dir.join(p).exists() {
            return Err(format!(
                "backup path {p} does not exist in {}",
                inst.dir.display()
            ));
        }
        if !inst.dir.join(p).is_dir() {
            return Err(format!("backup path {p} is not a folder"));
        }
    }
    let parent = backups_root.join(&inst.name);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&parent)
        .map_err(|e| format!("{}: {e}", parent.display()))?;
    let mut secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    // Ids are epoch seconds; if one already exists (backup right after backup/restore), take the next free second.
    while parent.join(secs.to_string()).exists() || parent.join(format!("{secs}.partial")).exists()
    {
        secs += 1;
    }
    let tmp = parent.join(format!("{secs}.partial"));
    let fin = parent.join(secs.to_string());
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;

    // On failure the partial dir is left for inspection; it is never listed or pruned.
    for d in &b.dumps {
        log(&format!("dumping {} ({})", d.output, d.service));
        let args: Vec<&str> = ["exec", "-T", d.service.as_str()]
            .into_iter()
            .chain(d.run.iter().map(String::as_str))
            .collect();
        let out = runner::compose(inst, &args)
            .await
            .map_err(|e| format!("dump {}: {e}", d.output))?;
        if out.trim().is_empty() {
            return Err(format!(
                "dump {} produced no output (partial snapshot in {})",
                d.output,
                tmp.display()
            ));
        }
        write_private(&tmp.join(&d.output), out.as_bytes())
            .map_err(|e| format!("{}: {e}", d.output))?;
    }
    let external = external_paths(inst, &wanted);
    for (p, target) in &external {
        log(&format!(
            "NOT archived: {p} is a link to {target}; its files stay there, back that folder up separately"
        ));
    }
    // Restore and verify read this list to know which folders the archive does not hold.
    if !external.is_empty() || !not_yet.is_empty() {
        let list: String = external
            .iter()
            .map(|(p, t)| format!("{p}\t{t}\n"))
            .chain(
                not_yet
                    .iter()
                    .map(|p| format!("{p}\t(did not exist yet)\n")),
            )
            .collect();
        write_private(&tmp.join(EXTERNAL), list.as_bytes())
            .map_err(|e| format!("{EXTERNAL}: {e}"))?;
    }
    let paths: Vec<String> = wanted
        .iter()
        .filter(|p| !external.iter().any(|(e, _)| e == *p))
        .cloned()
        .collect();
    if paths.is_empty() && b.dumps.is_empty() {
        return Err(format!(
            "nothing to archive: all backup paths are links to other places (partial snapshot in {})",
            tmp.display()
        ));
    }
    // Verify and restore read this: a later template may back up more folders than this one holds.
    let held: String = paths.iter().map(|p| format!("{p}\n")).collect();
    write_private(&tmp.join(PATHS), held.as_bytes()).map_err(|e| format!("{PATHS}: {e}"))?;
    if !paths.is_empty() {
        let image = helper_image(inst).await?;
        let dir =
            std::fs::canonicalize(&inst.dir).map_err(|e| format!("{}: {e}", inst.dir.display()))?;
        let archive = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp.join("files.tar.gz"))
            .map_err(|e| format!("files.tar.gz: {e}"))?;
        // Root inside a throwaway container so root-owned app data is readable;
        // the archive streams out through stdout, so the file stays ours.
        let mut cmd = Command::new("docker");
        if std::env::var_os("DOCKER_CONFIG").is_none()
            && let Some(data) = inst.dir.parent().and_then(Path::parent)
        {
            cmd.env("DOCKER_CONFIG", data.join("docker-config"));
        }
        cmd.args([
            "run",
            "--rm",
            "--network",
            "none",
            "--user",
            "0",
            "--entrypoint",
            "tar",
        ])
        .args(HELPER_LIMITS)
        .args(data_mounts(&dir, &paths, "/src", true))
        .args(["-w", "/src", &image, "--numeric-owner", "-czf", "-", "--"])
        .args(&paths)
        .stdout(std::process::Stdio::from(archive))
        .stderr(std::process::Stdio::piped());
        // The image was found above, so the app is paused only for the copy itself.
        log("archiving files");
        let out = while_paused(inst, log, async {
            cmd.spawn()
                .map_err(|e| format!("cannot run docker: {e}"))?
                .wait_with_output()
                .await
                .map_err(|e| format!("docker: {e}"))
        })
        .await??;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let tail: Vec<&str> = err.lines().take(5).collect();
            return Err(format!(
                "archiving failed (partial snapshot in {}): {}",
                tmp.display(),
                tail.join("; ")
            ));
        }
        if std::fs::metadata(tmp.join("files.tar.gz"))
            .map(|m| m.len())
            .unwrap_or(0)
            == 0
        {
            return Err(format!(
                "archive is empty (partial snapshot in {})",
                tmp.display()
            ));
        }
    }
    if is_adopted(inst) {
        snapshot_volumes_into(inst, &tmp, log).await?;
    }
    std::fs::rename(&tmp, &fin).map_err(|e| format!("finalise snapshot: {e}"))?;
    // The new snapshot is complete and in place: failing to delete OLD ones must not make the run fail
    // (an update would be refused with "snapshot failed" although the snapshot exists).
    let before = list(backups_root, &inst.name).len();
    if let Err(first) = prune(backups_root, &inst.name, keep) {
        log(&format!(
            "warning: {first}; retrying as root in a container"
        ));
        if let Err(e) = prune_as_root(backups_root, inst, keep).await {
            log(&format!("warning: old snapshots were not pruned: {e}"));
        }
    }
    let pruned = before.saturating_sub(list(backups_root, &inst.name).len());
    if pruned > 0 {
        log(&format!("pruned {pruned} old snapshot(s), keeping {keep}"));
    }
    Ok(fin)
}

/// Snapshots written as root (an old run, or `sudo dockwren backup`) cannot be deleted by the panel's
/// user; a throwaway root container can. Same selection as `prune`: only digits-only snapshot dirs.
async fn prune_as_root(backups_root: &Path, inst: &Instance, keep: usize) -> Result<(), String> {
    let all = list(backups_root, &inst.name);
    let old = all.len().saturating_sub(keep);
    if old == 0 {
        return Ok(());
    }
    let dir = std::fs::canonicalize(backups_root.join(&inst.name))
        .map_err(|e| format!("{}: {e}", backups_root.join(&inst.name).display()))?;
    let image = helper_image(inst).await?;
    for p in &all[..old] {
        let Some(n) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        remove_as_root(inst, &image, &dir.join(n))
            .await
            .map_err(|e| format!("removing snapshot {n}: {e}"))?;
    }
    Ok(())
}

/// CLI entry: look the instance up, find its template and snapshot it.
pub async fn snapshot_instance(
    cfg: &Config,
    templates: &[Template],
    name: &str,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<PathBuf, String> {
    let dir = cfg.instances_dir().join(name);
    let state = std::fs::read_to_string(dir.join("state.toml"))
        .map_err(|_| format!("no instance named {name}"))?;
    let state: State = toml::from_str(&state).map_err(|e| format!("state.toml: {e}"))?;
    let t = templates
        .iter()
        .find(|t| t.manifest.app.id == state.template)
        .ok_or_else(|| format!("template {} is not available", state.template))?;
    snapshot(
        &cfg.data_dir.join("backups"),
        &Instance {
            name: name.to_string(),
            dir,
        },
        t,
        log,
    )
    .await
}
