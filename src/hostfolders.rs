//! Folders of this server that an app is given (`MUSIC_PATH=/srv/music` and the like). A signed-in
//! browser must not be able to turn one into access to the whole server: choosing a folder takes
//! the password again, and system folders are refused outright.
//!
//! What counts is the model Docker resolves with the values that will run, never the text of the
//! file, so no spelling of a volume gets around it.

use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::template::Template;

/// No app gets these, anything below them, or a folder that contains one of them.
const SYSTEM: [&str; 15] = [
    "/bin",
    "/boot",
    "/dev",
    "/etc",
    "/lib",
    "/lib64",
    "/proc",
    "/root",
    "/run",
    "/sbin",
    "/sys",
    "/usr",
    "/var/lib/docker",
    "/var/run",
    "/var/spool",
];

fn why(p: &Path, data_dir: &Path) -> Option<&'static str> {
    if !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Some("is not a plain absolute path");
    }
    // `starts_with` compares whole path parts. The second test catches a parent: mounting
    // /var would hand over /var/lib/docker.
    let holds = |d: &Path| p.starts_with(d) || d.starts_with(p);
    if SYSTEM.iter().any(|d| holds(Path::new(d))) {
        return Some("is, or contains, a system folder");
    }
    if holds(data_dir) {
        return Some("is, or contains, Dockwren's own data");
    }
    let parts: Vec<&str> = p
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    if parts.iter().any(|s| s.starts_with('.')) {
        return Some("is a hidden folder, where keys and settings live");
    }
    if parts.first() == Some(&"home") && parts.len() < 3 {
        return Some("is a whole home folder; choose a folder inside it");
    }
    None
}

/// Why `folder` may not be handed to a container; None when it may. A link is followed when the
/// panel can see it, so it cannot lead to a refused place.
pub fn refusal(folder: &Path, data_dir: &Path) -> Option<String> {
    let real = folder.canonicalize().ok();
    let data_real = data_dir.canonicalize();
    let data = data_real.as_deref().unwrap_or(data_dir);
    why(folder, data_dir)
        .or_else(|| why(folder, data))
        .or_else(|| real.as_deref().and_then(|r| why(r, data)))
        .map(|w| {
            format!(
                "The folder {} cannot be given to an app: it {w}.",
                folder.display()
            )
        })
}

/// Sources of the bind mounts in `model` that lie outside `inside` (the instance's own folder).
fn binds(model: &Value, inside: &Path) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    let services = model.get("services").and_then(Value::as_object);
    for svc in services.into_iter().flat_map(|s| s.values()) {
        for v in svc
            .get("volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if v.get("type").and_then(Value::as_str) == Some("bind")
                && let Some(src) = v.get("source").and_then(Value::as_str)
                && !Path::new(src).starts_with(inside)
            {
                out.insert(PathBuf::from(src));
            }
        }
    }
    out
}

/// The server folders `compose` would mount with `env_text` as its `.env`.
pub async fn reached(
    data_dir: &Path,
    compose: &str,
    env_text: &str,
) -> Result<BTreeSet<PathBuf>, String> {
    let (model, scratch) = crate::stack::resolve_trusted(data_dir, compose, env_text).await?;
    Ok(binds(&model, &scratch))
}

/// [`reached`] for a template. A third-party one was approved with placeholder values, so its
/// model is checked again with the real ones (a variable may stand for a port or a volume).
pub async fn of_template(
    data_dir: &Path,
    t: &Template,
    env_text: &str,
) -> Result<BTreeSet<PathBuf>, String> {
    let (model, scratch) = if t.source.is_some() {
        crate::stack::resolve_raw(data_dir, &t.compose, env_text).await?
    } else {
        crate::stack::resolve_trusted(data_dir, &t.compose, env_text).await?
    };
    if t.source.is_some() {
        let lan: Vec<(u16, &str)> = t
            .manifest
            .lan_ports
            .iter()
            .map(|l| (l.port, l.protocol.as_str()))
            .collect();
        crate::stack::lint_model_with(
            &model,
            &scratch,
            &crate::stack::LintOpts {
                host_folders: true,
                binds_in_project: true,
                lan_ports: &lan,
                bind_ok: &[],
            },
        )?;
    }
    Ok(binds(&model, &scratch))
}

/// The folders among `folders` that nobody but the admin chose: not a default of a bundled or
/// local template. A third-party template's own defaults are not trusted.
pub fn chosen<'a>(t: &Template, folders: &'a BTreeSet<PathBuf>) -> Vec<&'a PathBuf> {
    let suggested: HashMap<&Path, ()> = t
        .manifest
        .fields
        .iter()
        .filter(|_| t.source.is_none())
        .filter_map(|f| f.default.as_deref())
        .map(|d| (Path::new(d), ()))
        .collect();
    folders
        .iter()
        .filter(|f| !suggested.contains_key(f.as_path()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_places_and_their_parents_are_refused() {
        let data = Path::new("/var/lib/dockwren");
        for bad in [
            "/",
            "/etc",
            "/etc/x",
            "/root/.ssh",
            "/var",
            "/var/lib",
            "/var/lib/docker/volumes",
            "/var/lib/dockwren/apps",
            "/var/spool/cron/crontabs",
            "/run/docker.sock",
            "/lib64",
            "/home",
            "/home/ann",
            "/home/ann/.ssh",
            "/srv/.hidden",
            "/srv/../etc",
            "relative/x",
        ] {
            assert!(refusal(Path::new(bad), data).is_some(), "{bad}");
        }
        for good in [
            "/srv/music",
            "/srv",
            "/mnt/disk/films",
            "/media/usb",
            "/opt/books",
            "/home/ann/Music",
            "/var/media",
            "/etcetera",
        ] {
            assert_eq!(refusal(Path::new(good), data), None, "{good}");
        }
    }

    #[test]
    fn a_link_to_a_system_folder_is_refused() {
        let dir = std::env::temp_dir().join(format!("dockwren-hf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("music");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/etc", &link).unwrap();
        assert!(refusal(&link, Path::new("/var/lib/dockwren")).is_some());
        std::fs::remove_file(&link).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn only_binds_outside_the_instance_count() {
        let model = serde_json::json!({"services": {"a": {"volumes": [
            {"type": "bind", "source": "/data/apps/x/data", "target": "/a"},
            {"type": "bind", "source": "/srv/music", "target": "/b"},
            {"type": "volume", "source": "named", "target": "/c"},
        ]}}});
        let got = binds(&model, Path::new("/data/apps/x"));
        assert_eq!(
            got.into_iter().collect::<Vec<_>>(),
            [PathBuf::from("/srv/music")]
        );
    }
}
