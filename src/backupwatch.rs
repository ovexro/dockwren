//! Tells the admin when the host's scheduled backup failed or stopped running, and, if
//! asked to, when it finished well.
//!
//! The scheduled backup runs outside the panel (a systemd timer), so the panel only reads
//! its status file: one line such as `2026-11-14 03:30:20 backup OK snapshots=6`. The check is
//! off unless `DOCKWREN_BACKUP_STATUS` names that file. A line containing the word `FAIL`
//! raises a warning; a file not touched for 36 hours raises one too (the timer died, the
//! disk is gone). The next good run clears it. A missing file stays silent.
//!
//! The "finished" message is off until switched on. A job that wants it to say more writes
//! `<status file>.report` just before the status file: title on the first line, text below.

use std::time::{Duration, SystemTime};

use crate::notify::{self, NewEvent, Severity, Shared};

const KIND: &str = "backup.failed";
const DONE: &str = "backup.succeeded";
/// A report this much older than the status line belongs to an earlier run.
const REPORT_SLACK: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_secs(900);
const STALE: Duration = Duration::from_secs(36 * 3600);

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Ok,
    Failed(String),
    Stale(u64),
}

/// Judge a status line and how old the file is.
fn judge(line: &str, age: Duration) -> Verdict {
    let line = line.trim();
    if line
        .split_whitespace()
        .any(|w| w == "FAIL" || w == "FAILED")
    {
        return Verdict::Failed(line.chars().take(300).collect());
    }
    if age > STALE {
        return Verdict::Stale(age.as_secs() / 3600);
    }
    Verdict::Ok
}

fn apply(shared: &Shared, v: &Verdict) {
    match v {
        Verdict::Ok => {
            notify::resolve(shared, KIND);
        }
        Verdict::Failed(line) => {
            notify::raise(
                shared,
                NewEvent::new("host", KIND, Severity::Warning, "Scheduled backup failed")
                    .body(format!("Last status: {line}")),
            );
        }
        Verdict::Stale(h) => {
            notify::raise(
            shared,
            NewEvent::new("host", KIND, Severity::Warning, "Scheduled backup is overdue")
                .body(format!(
                    "No backup status update for {h} hours. Check the backup timer and that the backup disk is mounted."
                )),
            );
        }
    }
}

/// The job's own words about the run that wrote the status file, if it left any.
fn report(path: &str) -> Option<String> {
    let status = std::fs::metadata(path).ok()?.modified().ok()?;
    let file = format!("{path}.report");
    let written = std::fs::metadata(&file).ok()?.modified().ok()?;
    if status.duration_since(written).unwrap_or_default() > REPORT_SLACK {
        return None;
    }
    std::fs::read_to_string(&file).ok()
}

/// Tell about a good run, once per status line. A newer one replaces the older in the list.
fn announce(shared: &Shared, line: &str, report: Option<&str>) {
    let line = line.trim();
    let key = format!("{DONE}:{line}");
    let mut s = shared.lock().unwrap();
    if line.is_empty() || !s.is_enabled(DONE) || s.has_key(&key) {
        return;
    }
    for old in s.open_keys_with_prefix(DONE) {
        s.supersede(&old);
    }
    let report = report.map(str::trim).filter(|r| !r.is_empty());
    let (title, body) = match report {
        Some(r) => {
            let (title, rest) = r.split_once('\n').unwrap_or((r, ""));
            (title.to_string(), rest.trim().to_string())
        }
        None => (
            "Scheduled backup finished".to_string(),
            format!("Last status: {line}"),
        ),
    };
    let mut event = NewEvent::new("host", DONE, Severity::Info, &title)
        .key(key)
        .quiet();
    if !body.is_empty() {
        event = event.body(body);
    }
    s.raise(event);
}

fn check(path: &str) -> Option<Verdict> {
    let line = std::fs::read_to_string(path).ok()?;
    let mtime = std::fs::metadata(path).ok()?.modified().ok()?;
    let age = SystemTime::now().duration_since(mtime).unwrap_or_default();
    Some(judge(&line, age))
}

pub fn spawn_checker(shared: Shared) {
    let Some(path) = std::env::var("DOCKWREN_BACKUP_STATUS")
        .ok()
        .filter(|p| !p.is_empty())
    else {
        return;
    };
    tokio::spawn(async move {
        loop {
            let wanted = {
                let s = shared.lock().unwrap();
                s.is_enabled(KIND) || s.is_enabled(DONE)
            };
            if wanted && let Some(v) = check(&path) {
                apply(&shared, &v);
                if v == Verdict::Ok
                    && let Ok(line) = std::fs::read_to_string(&path)
                {
                    announce(&shared, &line, report(&path).as_deref());
                }
            }
            tokio::time::sleep(POLL).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const H: u64 = 3600;

    #[test]
    fn judges_status_lines() {
        let fresh = Duration::from_secs(H);
        assert_eq!(
            judge("2026-11-14 03:30:20 backup OK snapshots=6\n", fresh),
            Verdict::Ok
        );
        assert!(matches!(
            judge("2026-11-14 03:30:20 backup FAIL restic exit 1", fresh),
            Verdict::Failed(_)
        ));
        assert_eq!(
            judge("x backup OK", Duration::from_secs(40 * H)),
            Verdict::Stale(40)
        );
        // A failure wins over staleness; "FAILSAFE" is not a failure.
        assert!(matches!(
            judge("x backup FAIL", Duration::from_secs(40 * H)),
            Verdict::Failed(_)
        ));
        assert_eq!(judge("x FAILSAFE ok", fresh), Verdict::Ok);
    }

    #[test]
    fn raises_once_and_clears_on_success() {
        let s: Shared = Arc::new(Mutex::new(notify::Store::memory()));
        let bad = Verdict::Failed("x backup FAIL".into());
        apply(&s, &bad);
        apply(&s, &bad);
        assert_eq!(s.lock().unwrap().open_events().len(), 1);
        apply(&s, &Verdict::Stale(40));
        assert_eq!(s.lock().unwrap().open_events().len(), 1);
        assert!(s.lock().unwrap().open_events()[0].title.contains("overdue"));
        apply(&s, &Verdict::Ok);
        assert!(s.lock().unwrap().open_events().is_empty());
    }

    #[test]
    fn a_good_run_is_told_once_and_only_when_asked_for() {
        let s: Shared = Arc::new(Mutex::new(notify::Store::memory()));
        let line = "2026-11-14 03:30:20 backup OK snapshots=6\n";
        announce(&s, line, None);
        assert!(s.lock().unwrap().open_events().is_empty(), "off by default");

        s.lock().unwrap().set_enabled(DONE, true);
        announce(&s, line, Some("Backup done\n\nfiles: 3\nsize: 1 MB\n"));
        announce(&s, line, Some("Backup done\n\nfiles: 3"));
        {
            let store = s.lock().unwrap();
            let open = store.open_events();
            assert_eq!(open.len(), 1);
            assert_eq!(open[0].title, "Backup done");
            assert_eq!(open[0].body.as_deref(), Some("files: 3\nsize: 1 MB"));
            assert_eq!(store.unread(), 0, "good news does not ring the bell");
            // Sent although the channel only asks for warnings.
            assert_eq!(store.outbox("ntfy", Severity::Warning).len(), 1);
        }
        // Dismissed, the same run stays told; the next one replaces the list entry.
        s.lock().unwrap().dismiss_all();
        announce(&s, line, None);
        assert!(s.lock().unwrap().open_events().is_empty());
        announce(&s, "2026-11-15 03:30:00 backup OK snapshots=7", None);
        announce(&s, "2026-11-16 03:30:00 backup OK snapshots=7", None);
        let store = s.lock().unwrap();
        assert_eq!(store.open_events().len(), 1);
        assert_eq!(store.open_events()[0].title, "Scheduled backup finished");
    }

    #[test]
    fn an_old_report_is_not_used_again() {
        let dir = std::env::temp_dir().join(format!("dockwren-bw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let status = dir.join("last-backup");
        let path = status.to_str().unwrap().to_string();
        std::fs::write(&status, "backup OK").unwrap();
        assert_eq!(report(&path), None);
        let file = dir.join("last-backup.report");
        std::fs::write(&file, "title\nbody").unwrap();
        assert_eq!(report(&path).as_deref(), Some("title\nbody"));
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(SystemTime::now() - 2 * REPORT_SLACK)
            .unwrap();
        assert_eq!(report(&path), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_file_is_silent() {
        assert_eq!(check("/nonexistent/dockwren-status"), None);
    }
}
