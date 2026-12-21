//! Copies of a pasted or adopted stack (restore tests, "duplicate"): the compose file is copied
//! as it is, so it still names the original's published ports (`127.0.0.1:8123:80`) and, for an
//! adopted stack, its host folders. Started as it is, the copy would fail on the busy port or
//! write into the live folders. `compose.copy.yaml` overrides both: new free ports, and every
//! host folder outside the stack's own folder replaced by a folder inside the copy.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde_json::Value;

use crate::runner::{self, Instance};

/// Override file of a copy, named in every compose call by `runner::compose_files`.
pub const COPY_YAML: &str = "compose.copy.yaml";
/// Maps each original host folder to its folder in the copy (JSON object), for the restore.
pub const FOLDERS_FILE: &str = "copy-folders.json";

/// What the override changes.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// Old published port -> new one.
    pub ports: BTreeMap<u16, u16>,
    /// Original host folder -> folder of the copy.
    pub folders: BTreeMap<String, String>,
    /// The override file's text.
    pub yaml: String,
}

fn q(s: &str) -> String {
    serde_json::to_string(s).expect("string serialises")
}

/// Builds the override from the live stack's model (`docker compose config --format json`).
/// `inside` is the live stack's own folder (its binds stay relative to the copy's folder),
/// `copy_dir` the copy's folder, `taken` the ports in use (new ones are added to it).
pub fn plan(
    model: &Value,
    inside: &Path,
    copy_dir: &Path,
    taken: &mut HashSet<u16>,
    free: &dyn Fn(u16) -> bool,
) -> Result<Plan, String> {
    let mut plan = Plan::default();
    let mut services = String::new();
    let empty = serde_json::Map::new();
    let svcs = model
        .get("services")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for (name, svc) in svcs {
        let mut body = String::new();
        let ports = svc.get("ports").and_then(Value::as_array);
        if let Some(list) = ports.filter(|l| !l.is_empty()) {
            body.push_str("    ports: !override\n");
            for p in list {
                let target = p.get("target").and_then(Value::as_u64).unwrap_or(0);
                let proto = p.get("protocol").and_then(Value::as_str).unwrap_or("tcp");
                let host = p.get("host_ip").and_then(Value::as_str).unwrap_or("");
                let old = p.get("published").and_then(Value::as_str).unwrap_or("");
                let new = match old.parse::<u16>() {
                    Ok(o) => {
                        let n = match plan.ports.get(&o) {
                            Some(n) => *n,
                            None => {
                                let n = crate::install::allocate(taken, free)?;
                                taken.insert(n);
                                plan.ports.insert(o, n);
                                n
                            }
                        };
                        n.to_string()
                    }
                    // Not a single number (a range, or none): Compose picks as it did before.
                    Err(_) => old.to_string(),
                };
                let host = if host.is_empty() {
                    String::new()
                } else {
                    format!("{host}:")
                };
                body.push_str(&format!(
                    "      - {}\n",
                    q(&format!("{host}{new}:{target}/{proto}"))
                ));
            }
        }
        let mut vols = String::new();
        for v in svc
            .get("volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if v.get("type").and_then(Value::as_str) != Some("bind") {
                continue;
            }
            let (Some(src), Some(target)) = (
                v.get("source").and_then(Value::as_str),
                v.get("target").and_then(Value::as_str),
            ) else {
                continue;
            };
            if Path::new(src).starts_with(inside) {
                continue;
            }
            let n = plan.folders.len();
            let dest = plan
                .folders
                .entry(src.to_string())
                .or_insert_with(|| {
                    copy_dir
                        .join("data")
                        .join("host-folders")
                        .join((n + 1).to_string())
                        .display()
                        .to_string()
                })
                .clone();
            vols.push_str(&format!(
                "      - type: bind\n        source: {}\n        target: {}\n",
                q(&dest),
                q(target)
            ));
            if v.get("read_only").and_then(Value::as_bool) == Some(true) {
                vols.push_str("        read_only: true\n");
            }
        }
        if !vols.is_empty() {
            body.push_str("    volumes:\n");
            body.push_str(&vols);
        }
        if !body.is_empty() {
            services.push_str(&format!("  {}:\n{body}", q(name)));
        }
    }
    if !services.is_empty() {
        plan.yaml = format!("services:\n{services}");
    }
    Ok(plan)
}

/// Writes the override and the folder map into `copy_dir` (nothing when there is nothing to
/// change) and creates the copy's folders. Returns what was changed.
pub async fn prepare(
    live: &Instance,
    copy_dir: &Path,
    taken: &mut HashSet<u16>,
) -> Result<Plan, String> {
    let json = runner::compose(live, &["config", "--format", "json"]).await?;
    let model: Value =
        serde_json::from_str(&json).map_err(|e| format!("unreadable compose model: {e}"))?;
    let plan = plan(
        &model,
        &live.dir,
        copy_dir,
        taken,
        &crate::install::port_is_free,
    )?;
    if plan.yaml.is_empty() {
        return Ok(plan);
    }
    runner::write_private(&copy_dir.join(COPY_YAML), &plan.yaml)
        .map_err(|e| format!("{COPY_YAML}: {e}"))?;
    if !plan.folders.is_empty() {
        for dest in plan.folders.values() {
            std::fs::create_dir_all(dest).map_err(|e| format!("{dest}: {e}"))?;
        }
        let text = serde_json::to_string(&plan.folders).map_err(|e| e.to_string())?;
        runner::write_private(&copy_dir.join(FOLDERS_FILE), &text)
            .map_err(|e| format!("{FOLDERS_FILE}: {e}"))?;
    }
    let new: Vec<u16> = plan.ports.values().copied().collect();
    runner::write_ports(copy_dir, &new).map_err(|e| format!("ports: {e}"))?;
    Ok(plan)
}

/// Free bytes on the filesystem holding `path` (`df`), `None` when it cannot be told.
async fn free_bytes(path: &Path) -> Option<u64> {
    let out = tokio::process::Command::new("df")
        .args(["--output=avail", "-B1"])
        .arg(path)
        .output()
        .await
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .nth(1)?
        .trim()
        .parse()
        .ok()
}

/// A copy unpacks every host folder of the snapshot again: refuse when the disk could not hold
/// three times the archives (they are compressed).
pub async fn enough_disk(data_dir: &Path, snap: &Path) -> Result<(), String> {
    let need: u64 = std::fs::read_dir(snap)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("bind-"))
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum::<u64>()
        * 3;
    match free_bytes(data_dir).await {
        Some(free) if need > free => Err(format!(
            "its host folders need about {} MiB for a copy, only {} MiB are free",
            need >> 20,
            free >> 20
        )),
        _ => Ok(()),
    }
}

/// Original host folder -> folder of this copy, when the instance is a copy made with one.
pub fn folder_map(dir: &Path) -> Option<BTreeMap<String, String>> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(FOLDERS_FILE)).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model() -> Value {
        json!({"services": {
            "web": {
                "ports": [
                    {"host_ip": "127.0.0.1", "target": 80, "published": "8123", "protocol": "tcp"},
                    {"host_ip": "127.0.0.1", "target": 81, "published": "8124", "protocol": "tcp"}
                ],
                "volumes": [
                    {"type": "bind", "source": "/srv/app/data", "target": "/data"},
                    {"type": "bind", "source": "/srv/app/conf", "target": "/conf", "read_only": true},
                    {"type": "bind", "source": "/var/lib/dockwren/instances/x/data/db", "target": "/db"},
                    {"type": "volume", "source": "named", "target": "/n"}
                ]
            },
            "worker": {
                "volumes": [{"type": "bind", "source": "/srv/app/data", "target": "/w"}]
            },
            "plain": {"image": "x"}
        }})
    }

    #[test]
    fn ports_and_outside_folders_are_replaced_inside_folders_are_kept() {
        let mut taken: HashSet<u16> = HashSet::new();
        let p = plan(
            &model(),
            Path::new("/var/lib/dockwren/instances/x"),
            Path::new("/var/lib/dockwren/instances/copy"),
            &mut taken,
            &|_| true,
        )
        .unwrap();
        assert_eq!(p.ports.len(), 2);
        assert!(p.ports.keys().eq([8123, 8124].iter()));
        assert!(p.ports.values().all(|n| taken.contains(n)));
        // The same host folder in two services maps to one folder of the copy.
        assert_eq!(p.folders.len(), 2);
        let data = &p.folders["/srv/app/data"];
        assert!(data.starts_with("/var/lib/dockwren/instances/copy/data/host-folders/"));
        assert!(p.yaml.contains("ports: !override"));
        assert!(p.yaml.contains(&format!("{data}\"")));
        assert!(p.yaml.contains("read_only: true"));
        assert!(!p.yaml.contains("instances/x/data/db"), "{}", p.yaml);
        assert!(!p.yaml.contains("plain"), "{}", p.yaml);
        assert!(!p.yaml.contains("\"/n\""), "{}", p.yaml);
    }

    #[test]
    fn a_stack_without_ports_or_outside_folders_needs_no_override() {
        let m = json!({"services": {"a": {"volumes": [
            {"type": "bind", "source": "/i/x/data", "target": "/d"}]}}});
        let p = plan(
            &m,
            Path::new("/i/x"),
            Path::new("/i/y"),
            &mut HashSet::new(),
            &|_| true,
        )
        .unwrap();
        assert_eq!(p, Plan::default());
    }

    #[test]
    fn a_taken_port_is_never_reused() {
        let mut taken: HashSet<u16> = HashSet::new();
        let m = json!({"services": {"a": {"ports": [
            {"host_ip": "127.0.0.1", "target": 80, "published": "8123", "protocol": "tcp"}]}}});
        let first = plan(&m, Path::new("/i"), Path::new("/c"), &mut taken, &|_| true).unwrap();
        let second = plan(&m, Path::new("/i"), Path::new("/c"), &mut taken, &|_| true).unwrap();
        assert_ne!(first.ports[&8123], second.ports[&8123]);
    }
}
