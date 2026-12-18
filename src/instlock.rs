//! One operation at a time per app, across processes.
//!
//! The panel keeps a job registry in memory, which stops two panel jobs on the same app. It
//! cannot see a `dockwren remove` (or update, backup, restore) typed in a terminal, and the
//! terminal cannot see the panel. Both take an advisory `flock` on `<data>/locks/<app>.lock`
//! first, so whichever comes second is refused with a clear message. The kernel drops the lock
//! when the process ends, so a crash never leaves a stale one behind.

use std::fs::{File, OpenOptions, TryLockError};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

/// Held while an operation runs on one app; released on drop.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

/// Why a lock was not taken.
#[derive(Debug)]
pub enum Refused {
    /// Something else is working on the app.
    Busy(String),
    /// The lock file could not be made or used (permissions, disk).
    Broken(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Busy(m) | Self::Broken(m)) = self;
        f.write_str(m)
    }
}

impl From<Refused> for String {
    fn from(r: Refused) -> String {
        r.to_string()
    }
}

/// Take the lock for `name`, or say that something else is working on it.
pub fn acquire(data_dir: &Path, name: &str) -> Result<InstanceLock, Refused> {
    let dir = data_dir.join("locks");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| Refused::Broken(format!("cannot create {}: {e}", dir.display())))?;
    let path = dir.join(format!("{name}.lock"));
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| Refused::Broken(format!("cannot open {}: {e}", path.display())))?;
    match file.try_lock() {
        Ok(()) => Ok(InstanceLock { _file: file }),
        Err(TryLockError::WouldBlock) => Err(Refused::Busy(format!(
            "{name} is busy: another Dockwren operation (a panel job or a command) is running on it. Wait for it to finish, then try again."
        ))),
        Err(TryLockError::Error(e)) => Err(Refused::Broken(format!(
            "cannot lock {}: {e}",
            path.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "dockwren-test-instlock-{tag}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_second_taker_is_refused_until_the_first_lets_go() {
        let d = tmp("second");
        let first = acquire(&d, "web").unwrap();
        let err = acquire(&d, "web").unwrap_err();
        assert!(
            matches!(&err, Refused::Busy(m) if m.contains("web is busy")),
            "{err}"
        );
        drop(first);
        assert!(acquire(&d, "web").is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn different_apps_do_not_block_each_other() {
        let d = tmp("apps");
        let _a = acquire(&d, "web").unwrap();
        assert!(acquire(&d, "db").is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn lock_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("mode");
        let _l = acquire(&d, "web").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&d.join("locks")), 0o700);
        assert_eq!(mode(&d.join("locks/web.lock")), 0o600);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
