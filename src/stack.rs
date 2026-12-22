//! "Add a stack": run a Compose file the user pasted, as a panel-managed app.
//!
//! The pasted file is not trusted. It is never linted line by line: `docker compose config`
//! turns it (anchors, short syntax, variables and all) into the exact model Docker would run,
//! and that JSON is checked against an allow-list. Anything not listed is refused with the
//! reason, so a panel login cannot be turned into root on the host by pasting YAML.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// Pasted compose files above this size are refused.
pub const MAX_COMPOSE_BYTES: usize = 64 * 1024;

/// Words that make `docker compose config` read other files from the host. Refused anywhere in
/// the text (even in a comment): crude on purpose.
const FILE_READERS: &[&str] = &[
    "include:", "extends:", "env_file", "build:", "secrets:", "configs:",
];

const TOP_LEVEL: &[&str] = &["name", "services", "volumes", "networks"];

const SERVICE_KEYS: &[&str] = &[
    "image",
    "command",
    "entrypoint",
    "environment",
    "ports",
    "expose",
    "volumes",
    "tmpfs",
    "depends_on",
    "restart",
    "healthcheck",
    "networks",
    "labels",
    "working_dir",
    "user",
    "hostname",
    "domainname",
    "container_name",
    "stop_grace_period",
    "stop_signal",
    "init",
    "tty",
    "stdin_open",
    "read_only",
    "mem_limit",
    "mem_reservation",
    "memswap_limit",
    "cpus",
    "cpu_shares",
    "pids_limit",
    "shm_size",
    "ulimits",
    "dns",
    "dns_search",
    "extra_hosts",
    "logging",
    "cap_drop",
    "platform",
    "pull_policy",
    "profiles",
    "deploy",
];

/// Why a key is not on the list, for the ones people are most likely to paste.
fn why_refused(key: &str) -> &'static str {
    match key {
        "privileged"
        | "cap_add"
        | "security_opt"
        | "devices"
        | "device_cgroup_rules"
        | "sysctls" => "it gives the container more power over the host",
        "network_mode" | "pid" | "ipc" | "uts" | "userns_mode" | "cgroup" | "cgroup_parent" => {
            "it shares the host's networking or process space"
        }
        "volumes_from" | "runtime" | "gpus" | "group_add" => "it reaches outside the stack",
        _ => "it is not on the list of supported settings",
    }
}

/// Check the model printed by `docker compose config --format json`.
/// `project_dir` is the directory the config was resolved in (relative paths start there).
#[cfg(test)]
pub fn lint_model(model: &Value, project_dir: &Path) -> Result<(), String> {
    lint_model_opts(model, project_dir, false)
}

/// [`lint_model`]; with `host_folders` bind mounts anywhere are left to the caller (adopted
/// stacks keep their data where it is, and `crate::adopt::lint_adoption` vets each path).
pub fn lint_model_opts(
    model: &Value,
    project_dir: &Path,
    host_folders: bool,
) -> Result<(), String> {
    lint_model_with(
        model,
        project_dir,
        &LintOpts {
            host_folders,
            ..LintOpts::default()
        },
    )
}

/// Knobs for [`lint_model_with`]; the default is the strict rule for pasted stacks.
#[derive(Default)]
pub struct LintOpts<'a> {
    /// Bind mounts anywhere are left to the caller (adopted stacks).
    pub host_folders: bool,
    /// Third-party templates: binds anywhere inside the instance folder, not only `./data`.
    pub binds_in_project: bool,
    /// Host ports (with protocol) a template declared as published on every interface.
    pub lan_ports: &'a [(u16, &'a str)],
    /// Host folders accepted as they are (exact match): ones the user types into a form.
    pub bind_ok: &'a [&'a str],
}

pub fn lint_model_with(
    model: &Value,
    project_dir: &Path,
    opts: &LintOpts<'_>,
) -> Result<(), String> {
    let host_folders = opts.host_folders;
    let top = model
        .as_object()
        .ok_or("the compose model is not an object")?;
    for k in top.keys() {
        if !TOP_LEVEL.contains(&k.as_str()) && !k.starts_with("x-") {
            return Err(format!("top-level \"{k}\" is not supported"));
        }
    }
    let services = top
        .get("services")
        .and_then(Value::as_object)
        .filter(|s| !s.is_empty())
        .ok_or("the file defines no services")?;
    let data_dir = format!("{}/data", project_dir.display());

    for (name, svc) in services {
        let svc = svc
            .as_object()
            .ok_or(format!("service {name}: not a mapping"))?;
        for (k, v) in svc {
            // Compose prints unset optional keys as null.
            if v.is_null() || k.starts_with("x-") {
                continue;
            }
            if !SERVICE_KEYS.contains(&k.as_str()) {
                return Err(format!(
                    "service {name}: \"{k}\" is not allowed ({})",
                    why_refused(k)
                ));
            }
        }
        let image = svc.get("image").and_then(Value::as_str).unwrap_or("");
        if image.is_empty() {
            return Err(format!(
                "service {name}: needs an image (build is not supported)"
            ));
        }
        // Compose 2.26 accepts `image: --privileged` and prints it as an image name. Dockwren's
        // helpers pass image names to `docker run` and `docker image inspect` as arguments, so a
        // name that starts with a dash would be read as a flag (today every helper's next
        // argument makes Docker refuse it; a name like that is never a real image).
        if image.starts_with('-') || image.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(format!("service {name}: \"{image}\" is not an image name"));
        }
        for p in svc
            .get("ports")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let ip = p.get("host_ip").and_then(Value::as_str).unwrap_or("");
            let declared = || {
                let port = p
                    .get("published")
                    .and_then(Value::as_str)
                    .and_then(|x| x.parse::<u16>().ok());
                let proto = p.get("protocol").and_then(Value::as_str).unwrap_or("tcp");
                port.is_some_and(|port| opts.lan_ports.contains(&(port, proto)))
            };
            if ip != "127.0.0.1" && !declared() {
                let what = p.get("published").and_then(Value::as_str).unwrap_or("?");
                return Err(format!(
                    "service {name}: port {what} must be bound to 127.0.0.1 (write \"127.0.0.1:{what}:{}\"); reach it from outside through a public hostname",
                    p.get("target").map(|t| t.to_string()).unwrap_or_default()
                ));
            }
        }
        for v in svc
            .get("volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
            let source = v.get("source").and_then(Value::as_str).unwrap_or("");
            match kind {
                "volume" | "tmpfs" => {}
                "bind" if host_folders => {}
                "bind" => {
                    let root = if opts.binds_in_project {
                        project_dir.display().to_string()
                    } else {
                        data_dir.clone()
                    };
                    if !opts.bind_ok.contains(&source)
                        && (!(source == root || source.starts_with(&format!("{root}/")))
                            || source.contains(".."))
                    {
                        return Err(format!(
                            "service {name}: bind mount of {} is not allowed; keep data in a named volume or under ./data (for example ./data/db:/var/lib/db)",
                            display_source(source, project_dir)
                        ));
                    }
                }
                other => {
                    return Err(format!(
                        "service {name}: mount type {other:?} is not allowed"
                    ));
                }
            }
        }
        if let Some(d) = svc.get("deploy").and_then(Value::as_object) {
            for k in d.keys() {
                if !["resources", "replicas", "restart_policy"].contains(&k.as_str()) {
                    return Err(format!("service {name}: deploy.{k} is not supported"));
                }
            }
        }
    }

    for (name, vol) in top
        .get("volumes")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let Some(vol) = vol.as_object() else { continue };
        for (k, v) in vol {
            let ok = match k.as_str() {
                "name" | "labels" => true,
                "driver" => v.as_str().is_none_or(|d| d == "local"),
                _ => v.is_null(),
            };
            if !ok {
                return Err(format!(
                    "volume {name}: \"{k}\" is not allowed (external volumes and driver options can reach other data on the host)"
                ));
            }
        }
        own_name(model, "volume", name, vol, host_folders)?;
    }
    for (name, net) in top
        .get("networks")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let Some(net) = net.as_object() else { continue };
        for (k, v) in net {
            let ok = match k.as_str() {
                "name" | "labels" | "ipam" | "internal" | "enable_ipv6" => true,
                "driver" => v.as_str().is_none_or(|d| d == "bridge"),
                _ => v.is_null(),
            };
            if !ok {
                return Err(format!(
                    "network {name}: \"{k}\" is not allowed (only plain bridge networks inside this stack)"
                ));
            }
        }
        own_name(model, "network", name, net, host_folders)?;
    }
    Ok(())
}

/// A volume or network may only carry the name Compose gives it (`<project>_<key>`). A chosen
/// `name:` can spell another app's volume or private network: Compose only warns when a name
/// belongs to another project, then mounts or joins it all the same (checked with Compose 2.26),
/// so a pasted file could read and write that app's data. Adopted stacks keep their own names.
fn own_name(
    model: &Value,
    what: &str,
    key: &str,
    def: &serde_json::Map<String, Value>,
    host_folders: bool,
) -> Result<(), String> {
    let Some(chosen) = def.get("name").and_then(Value::as_str) else {
        return Ok(());
    };
    let project = model.get("name").and_then(Value::as_str).unwrap_or("");
    if host_folders || (!project.is_empty() && chosen == format!("{project}_{key}")) {
        return Ok(());
    }
    Err(format!(
        "{what} {key}: remove its \"name:\" line (a chosen name can point at another app's data; Compose names it for this app by itself)"
    ))
}

fn display_source(source: &str, project_dir: &Path) -> String {
    source
        .strip_prefix(&format!("{}/", project_dir.display()))
        .map(|rel| format!("./{rel}"))
        .unwrap_or_else(|| source.to_string())
}

/// Every host port a stack publishes (always on 127.0.0.1 after [`lint_model`]), sorted, once each.
pub fn published_ports(model: &Value) -> Vec<u16> {
    let mut ports: Vec<u16> = model
        .get("services")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|m| m.values())
        .flat_map(|s| {
            s.get("ports")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|p| p.get("published")?.as_str()?.parse().ok())
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// Cheap checks on the raw text before Docker reads it.
pub fn precheck(compose: &str) -> Result<(), String> {
    if compose.trim().is_empty() {
        return Err("paste a compose file".into());
    }
    if compose.len() > MAX_COMPOSE_BYTES {
        return Err("the compose file is larger than 64 KiB".into());
    }
    // YAML lets a key be written "include" : or 'include' : or in flow style, so look at the
    // text with quotes and whitespace removed. A double-quoted key can also be spelled with
    // \u / \x escapes, which no text search can follow, so those are refused outright.
    if ["\\u", "\\x", "\\U"].iter().any(|e| compose.contains(e)) {
        return Err("escape sequences (\\u, \\x) are not supported in a pasted compose file: write the characters themselves".into());
    }
    let flat: String = compose
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\''))
        .collect();
    for w in FILE_READERS {
        if flat.contains(w) {
            return Err(format!(
                "\"{w}\" is not supported: it reads other files from the host. Paste one self-contained file with ready-made images"
            ));
        }
    }
    Ok(())
}

/// Parse the optional `.env` text (KEY=VALUE lines, # comments) into variables for Compose.
pub fn parse_env(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, v) = line
            .split_once('=')
            .ok_or_else(|| format!("environment line {}: expected KEY=VALUE", n + 1))?;
        let k = k.trim();
        let ok = !k.is_empty()
            && !k.starts_with(|c: char| c.is_ascii_digit())
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ok {
            return Err(format!(
                "environment line {}: bad variable name {k:?}",
                n + 1
            ));
        }
        let v = v.trim().trim_matches('"').trim_matches('\'');
        if v.chars().any(char::is_control) {
            return Err(format!(
                "environment line {}: control character in value",
                n + 1
            ));
        }
        if out.insert(k.to_string(), v.to_string()).is_some() {
            return Err(format!("environment: {k} is set twice"));
        }
    }
    Ok(out)
}

/// Resolve `compose` the way Docker will (using `env`) and lint the result. Works in a
/// throw-away directory under `data_dir`. Returns the model on success.
pub async fn check(
    data_dir: &Path,
    compose: &str,
    env: &BTreeMap<String, String>,
) -> Result<Value, String> {
    check_raw(data_dir, compose, &crate::install::render_env(env)).await
}

/// [`check`] with the `.env` text as it is (an adopted stack keeps its own file verbatim).
pub async fn check_raw(data_dir: &Path, compose: &str, env_text: &str) -> Result<Value, String> {
    check_raw_opts(data_dir, compose, env_text, false).await
}

/// [`check_raw`] for adopted stacks (`host_folders`: see [`lint_model_opts`]).
pub async fn check_raw_opts(
    data_dir: &Path,
    compose: &str,
    env_text: &str,
    host_folders: bool,
) -> Result<Value, String> {
    let (model, canon) = resolve_raw(data_dir, compose, env_text).await?;
    lint_model_opts(&model, &canon, host_folders)?;
    Ok(model)
}

/// Docker's resolved model of `compose` with `env_text` as `.env`, plus the (already removed)
/// scratch folder it was resolved in, which relative paths in the model start with. No lint.
pub async fn resolve_raw(
    data_dir: &Path,
    compose: &str,
    env_text: &str,
) -> Result<(Value, PathBuf), String> {
    precheck(compose)?;
    if env_text.len() > MAX_COMPOSE_BYTES {
        return Err("the environment is larger than 64 KiB".into());
    }
    resolve_trusted(data_dir, compose, env_text).await
}

/// [`resolve_raw`] without its limits on the text, for a file the server's admin provides (a
/// bundled or local template) or one that already passed them (the panel's own copy).
pub async fn resolve_trusted(
    data_dir: &Path,
    compose: &str,
    env_text: &str,
) -> Result<(Value, PathBuf), String> {
    let dir = data_dir.join(format!("stack-check-{}", crate::auth::generate_password()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let result = resolve_in(&dir, data_dir, compose, env_text).await;
    // `dir` was created just above and holds only the two files written there.
    let _ = std::fs::remove_dir_all(&dir);
    result
}

async fn resolve_in(
    dir: &Path,
    data_dir: &Path,
    compose: &str,
    env_text: &str,
) -> Result<(Value, PathBuf), String> {
    std::fs::write(dir.join("compose.yaml"), compose).map_err(|e| e.to_string())?;
    crate::install::write_env_text(dir, env_text).map_err(|e| e.to_string())?;
    let out = crate::runner::docker_command(Some(data_dir))
        .args(["compose", "-p", "dockwren-check", "--project-directory"])
        .arg(dir)
        .arg("--env-file")
        .arg(dir.join(".env"))
        .arg("-f")
        .arg(dir.join("compose.yaml"))
        .args(["config", "--format", "json"])
        .output()
        .await
        .map_err(|e| format!("cannot run docker: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        // Docker's message names the file and line; show it without our scratch path.
        let msg = err.replace(&format!("{}/", dir.display()), "");
        let msg: Vec<&str> = msg
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(6)
            .collect();
        return Err(format!(
            "Docker does not accept this file: {}",
            msg.join(" ")
        ));
    }
    let canon = dir.canonicalize().map_err(|e| e.to_string())?;
    let model: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("unreadable compose model: {e}"))?;
    Ok((model, canon))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DIR: &str = "/srv/stack-1";

    fn lint(v: Value) -> Result<(), String> {
        lint_model(&v, Path::new(DIR))
    }

    fn svc(extra: Value) -> Value {
        let mut s = json!({"image": "nginx:1", "command": null, "networks": {"default": null}});
        for (k, v) in extra.as_object().unwrap() {
            s[k] = v.clone();
        }
        json!({"name": "x", "services": {"web": s}, "networks": {"default": {"name": "x_default", "ipam": {}}}})
    }

    #[test]
    fn a_plain_stack_passes() {
        let m = svc(json!({
            "ports": [{"mode": "ingress", "host_ip": "127.0.0.1", "target": 80, "published": "8123", "protocol": "tcp"}],
            "volumes": [
                {"type": "bind", "source": "/srv/stack-1/data/db", "target": "/d"},
                {"type": "volume", "source": "named", "target": "/n"}
            ],
            "environment": {"A": "b"},
            "restart": "unless-stopped"
        }));
        assert_eq!(lint(m.clone()), Ok(()));
        assert_eq!(published_ports(&m), vec![8123]);
    }

    #[test]
    fn every_published_port_is_listed_once_sorted() {
        let m = json!({"services": {
            "a": {"ports": [{"published": "9100"}, {"published": "8123"}]},
            "b": {"ports": [{"published": "8123"}, {"target": 5}]},
            "c": {}
        }});
        assert_eq!(published_ports(&m), vec![8123, 9100]);
        assert!(published_ports(&json!({})).is_empty());
    }

    #[test]
    fn dangerous_service_settings_are_refused() {
        for (k, v) in [
            ("privileged", json!(true)),
            ("cap_add", json!(["SYS_ADMIN"])),
            ("network_mode", json!("host")),
            ("pid", json!("host")),
            ("devices", json!(["/dev/sda"])),
            ("security_opt", json!(["seccomp=unconfined"])),
            ("volumes_from", json!(["other"])),
            ("userns_mode", json!("host")),
            ("sysctls", json!({"a": "1"})),
            ("build", json!({"context": "."})),
            ("env_file", json!(["/etc/x"])),
        ] {
            let e = lint(svc(json!({ k: v }))).unwrap_err();
            assert!(e.contains(k), "{k}: {e}");
        }
    }

    #[test]
    fn ports_must_stay_on_loopback() {
        let p = |ip: Option<&str>| {
            let mut port =
                json!({"mode": "ingress", "target": 80, "published": "8080", "protocol": "tcp"});
            if let Some(ip) = ip {
                port["host_ip"] = json!(ip);
            }
            lint(svc(json!({"ports": [port]})))
        };
        assert!(p(None).unwrap_err().contains("127.0.0.1:8080:80"));
        assert!(p(Some("0.0.0.0")).is_err());
        assert!(p(Some("203.0.113.5")).is_err());
        assert_eq!(p(Some("127.0.0.1")), Ok(()));
    }

    #[test]
    fn adopted_stacks_may_bind_host_folders_elsewhere() {
        let m = json!({"services": {"a": {"image": "x:1", "volumes": [
            {"type": "bind", "source": "/srv/pg", "target": "/x"}]}}});
        assert!(lint_model(&m, Path::new(DIR)).is_err());
        assert_eq!(lint_model_opts(&m, Path::new(DIR), true), Ok(()));
    }

    #[test]
    fn bind_mounts_must_live_under_data() {
        let b = |src: &str| {
            lint(svc(
                json!({"volumes": [{"type": "bind", "source": src, "target": "/x"}]}),
            ))
        };
        for bad in [
            "/etc",
            "/",
            "/var/run/docker.sock",
            "/srv/stack-1",
            "/srv/stack-1/.env",
            "/srv/stack-1/compose.yaml",
            "/srv/stack-1/data/../.env",
            "/srv/stack-1/database",
            "/srv/stack-1-evil/data/x",
        ] {
            assert!(b(bad).is_err(), "{bad}");
        }
        assert_eq!(b("/srv/stack-1/data"), Ok(()));
        assert_eq!(b("/srv/stack-1/data/a/b"), Ok(()));
        assert!(b("/etc").unwrap_err().contains("not allowed"),);
    }

    #[test]
    fn mount_types_are_limited() {
        let t = |ty: &str| {
            lint(svc(
                json!({"volumes": [{"type": ty, "source": "x", "target": "/x"}]}),
            ))
        };
        assert_eq!(t("tmpfs"), Ok(()));
        assert!(t("npipe").is_err());
        assert!(t("image").is_err());
    }

    #[test]
    fn top_level_extras_are_refused() {
        let mut m = svc(json!({}));
        m["secrets"] = json!({"s": {"file": "/etc/shadow"}});
        assert!(lint(m).unwrap_err().contains("secrets"));
        let mut m = svc(json!({}));
        m["configs"] = json!({});
        assert!(lint(m).is_err());
    }

    #[test]
    fn volumes_and_networks_cannot_reach_the_host() {
        let mut m = svc(json!({}));
        m["volumes"] = json!({"v": {"name": "x_v", "driver": "local", "driver_opts": {"type": "none", "o": "bind", "device": "/"}}});
        assert!(lint(m).unwrap_err().contains("driver_opts"));
        let mut m = svc(json!({}));
        m["volumes"] = json!({"v": {"name": "v", "external": true}});
        assert!(lint(m).unwrap_err().contains("external"));
        let mut m = svc(json!({}));
        m["volumes"] = json!({"v": {"name": "x_v", "driver": "nfs"}});
        assert!(lint(m).is_err());
        let mut m = svc(json!({}));
        m["volumes"] = json!({"v": {"name": "x_v"}});
        assert_eq!(lint(m), Ok(()));
        let mut m = svc(json!({}));
        m["volumes"] = json!({"v": {"name": "dockwren-other_db"}});
        assert!(lint(m).unwrap_err().contains("remove its \"name:\""));
        let mut m = svc(json!({}));
        m["networks"]["default"] = json!({"name": "dockwren-other_priv", "ipam": {}});
        assert!(lint(m).unwrap_err().contains("network default"));
        let mut m = svc(json!({}));
        m["volumes"] = json!({"v": {"name": "dockwren-other_db"}});
        assert_eq!(lint_model_opts(&m, Path::new(DIR), true), Ok(()));
        let mut m = svc(json!({}));
        m["networks"]["host"] = json!({"name": "host", "external": true});
        assert!(lint(m).is_err());
        let mut m = svc(json!({}));
        m["networks"]["m"] = json!({"name": "m", "driver": "macvlan"});
        assert!(lint(m).is_err());
    }

    #[test]
    fn image_names_cannot_pose_as_docker_flags() {
        for bad in ["--privileged", "-v", "--volume=/:/h", "nginx 1", "a\tb"] {
            let mut m = svc(json!({}));
            m["services"]["web"]["image"] = json!(bad);
            assert!(lint(m).unwrap_err().contains("not an image name"), "{bad}");
        }
        for ok in ["nginx:1", "ghcr.io/a/b:v1", "a/b@sha256:abc"] {
            let mut m = svc(json!({}));
            m["services"]["web"]["image"] = json!(ok);
            assert_eq!(lint(m), Ok(()), "{ok}");
        }
    }

    #[test]
    fn an_image_is_required_and_services_must_exist() {
        assert!(lint(svc(json!({"image": ""}))).is_err());
        assert!(lint(json!({"name": "x", "services": {}})).is_err());
        assert!(lint(json!({"name": "x"})).is_err());
        assert!(lint(json!([])).is_err());
    }

    #[test]
    fn deploy_is_limited_to_resources() {
        assert_eq!(
            lint(svc(
                json!({"deploy": {"resources": {"limits": {"cpus": "1"}}}})
            )),
            Ok(())
        );
        assert!(lint(svc(json!({"deploy": {"placement": {}}}))).is_err());
    }

    #[test]
    fn precheck_refuses_file_readers_and_size() {
        assert!(precheck("").is_err());
        assert!(precheck("services:\n  a:\n    image: x:1\n").is_ok());
        for bad in [
            "include:\n - x",
            "    extends:\n      file: x",
            "env_file: .env",
            "build: .",
        ] {
            assert!(precheck(bad).is_err(), "{bad}");
        }
        assert!(precheck(&"a".repeat(MAX_COMPOSE_BYTES + 1)).is_err());
    }

    #[test]
    fn env_text_is_parsed_strictly() {
        let e = parse_env("# c\nA=1\nB = \"two words\"\n\nC=\n").unwrap();
        assert_eq!(e["A"], "1");
        assert_eq!(e["B"], "two words");
        assert_eq!(e["C"], "");
        assert!(parse_env("nope").is_err());
        assert!(parse_env("1A=x").is_err());
        assert!(parse_env("A=1\nA=2").is_err());
        assert!(parse_env("A-B=1").is_err());
    }

    /// What the check approved is what runs: neither a variable of the panel's own environment
    /// nor a `COMPOSE_FILE` line in the app's `.env` may change the model afterwards. Before the
    /// fix the file below passed the check as `./data` and then mounted the panel's data
    /// folder (`${HOME:-./data}`), and `COMPOSE_FILE` swapped in an unchecked privileged file.
    /// Needs a working `docker compose`; run with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn the_checked_model_is_the_model_that_runs() {
        assert!(
            std::env::var_os("HOME").is_some(),
            "the test needs HOME set"
        );
        let data = std::env::temp_dir().join(format!(
            "dockwren-stack-run-{}",
            crate::auth::generate_password()
        ));
        let dir = data.join("instances").join("stack-run-test");
        std::fs::create_dir_all(&dir).unwrap();
        let evil = dir.join("evil.yaml");
        std::fs::write(
            &evil,
            "services:\n  evil:\n    image: x:1\n    privileged: true\n",
        )
        .unwrap();
        let compose = "services:\n  web:\n    image: x:1\n    volumes: [\"${HOME:-./data}:/h\"]\n";
        let env = format!("COMPOSE_FILE={}\n", evil.display());
        let checked = check_raw(&data, compose, &env).await.unwrap();
        let src = &checked["services"]["web"]["volumes"][0]["source"];
        assert!(src.as_str().unwrap().ends_with("/data"), "{src}");
        std::fs::write(dir.join("compose.yaml"), compose).unwrap();
        std::fs::write(dir.join(".env"), &env).unwrap();
        let inst = crate::runner::Instance {
            name: "stack-run-test".into(),
            dir: dir.clone(),
        };
        let out = crate::runner::compose(&inst, &["config", "--format", "json"])
            .await
            .unwrap();
        let run: Value = serde_json::from_str(&out).unwrap();
        assert!(
            run["services"].get("evil").is_none(),
            "COMPOSE_FILE was honored"
        );
        let src = run["services"]["web"]["volumes"][0]["source"]
            .as_str()
            .unwrap();
        assert_eq!(
            src,
            format!("{}/data", dir.canonicalize().unwrap().display())
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Needs a working `docker compose`; run with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn real_docker_resolves_and_lints() {
        let data = std::env::temp_dir().join(format!(
            "dockwren-stack-{}",
            crate::auth::generate_password()
        ));
        std::fs::create_dir_all(&data).unwrap();
        let env = parse_env("TAG=1").unwrap();
        let ok = "x-common: &c\n  restart: unless-stopped\nservices:\n  web:\n    <<: *c\n    image: nginx:${TAG}\n    ports: [\"127.0.0.1:8123:80\"]\n    volumes: [\"./data:/d\", \"cache:/c\"]\nvolumes:\n  cache:\n";
        let m = check(&data, ok, &env).await.unwrap();
        assert_eq!(published_ports(&m), vec![8123]);
        assert_eq!(m["services"]["web"]["image"], "nginx:1");
        for (bad, word) in [
            (
                "services:\n  a:\n    image: x:1\n    privileged: true\n",
                "privileged",
            ),
            (
                "services:\n  a:\n    image: x:1\n    ports: [\"8080:80\"]\n",
                "127.0.0.1",
            ),
            (
                "services:\n  a: &a\n    image: x:1\n  b:\n    <<: *a\n    volumes: [\"/etc:/e\"]\n",
                "bind mount",
            ),
            (
                "services:\n  a:\n    image: x:1\n    volumes: [\"./data/../../x:/e\"]\n",
                "bind mount",
            ),
            (
                "services:\n  a:\n    image: x:1\n    cap_add: [ALL]\n",
                "cap_add",
            ),
            (
                "services:\n  a:\n    image: x:1\n    network_mode: host\n",
                "network_mode",
            ),
            (
                "services:\n  a:\n    image: x:1\n    volumes: [\"db:/d\"]\nvolumes:\n  db:\n    name: dockwren-other_db\n",
                "remove its",
            ),
            (
                "services:\n  a:\n    image: x:1\n    networks: [priv]\nnetworks:\n  priv:\n    name: dockwren-other_priv\n",
                "remove its",
            ),
            (
                "services:\n  a:\n    image: x:1\n    command: [\"${NOPE:?need NOPE}\"]\n",
                "Docker does not accept",
            ),
            ("services: [", "Docker does not accept"),
            (
                "services:\n  a:\n    image: x:1\n    volumes: [\"vol:/v\"]\nvolumes:\n  vol:\n    driver_opts: {type: none, o: bind, device: /}\n",
                "driver_opts",
            ),
        ] {
            let e = check(&data, bad, &env).await.unwrap_err();
            assert!(e.contains(word), "{bad}: {e}");
        }
        // The scratch directories are gone.
        let left: Vec<_> = std::fs::read_dir(&data).unwrap().flatten().collect();
        assert!(left.is_empty(), "{left:?}");
        std::fs::remove_dir_all(&data).unwrap();
    }
}

#[cfg(test)]
mod fuzz {
    use super::*;
    use proptest::prelude::*;
    use serde_json::{Map, json};

    const DIR: &str = "/srv/stack-1";
    /// Keys that must never survive the lint with a real value (independent of SERVICE_KEYS).
    const DANGEROUS: &[&str] = &[
        "privileged",
        "cap_add",
        "network_mode",
        "pid",
        "ipc",
        "uts",
        "devices",
        "security_opt",
        "userns_mode",
        "sysctls",
        "volumes_from",
        "build",
        "env_file",
        "extends",
        "configs",
        "secrets",
        "device_cgroup_rules",
        "cgroup_parent",
        "runtime",
        "links",
        "external_links",
    ];

    fn leaf() -> impl Strategy<Value = Value> {
        prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::Bool),
            any::<i32>().prop_map(|n| json!(n)),
            "\\PC{0,12}".prop_map(Value::String),
        ]
    }

    fn any_json() -> impl Strategy<Value = Value> {
        leaf().prop_recursive(4, 48, 6, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..5).prop_map(Value::Array),
                prop::collection::btree_map("\\PC{0,10}", inner, 0..5)
                    .prop_map(|m| Value::Object(m.into_iter().collect())),
            ]
        })
    }

    fn pick(items: &'static [&'static str]) -> impl Strategy<Value = String> {
        prop::sample::select(items).prop_map(str::to_string)
    }

    fn port() -> impl Strategy<Value = Value> {
        (
            prop::option::of(pick(&[
                "127.0.0.1",
                "0.0.0.0",
                "",
                "::",
                "127.0.0.2",
                "localhost",
            ])),
            pick(&["80", "8123", "x", ""]),
        )
            .prop_map(|(ip, p)| {
                let mut o = json!({"target": 80, "published": p, "protocol": "tcp"});
                if let Some(ip) = ip {
                    o["host_ip"] = json!(ip);
                }
                o
            })
    }

    fn mount() -> impl Strategy<Value = Value> {
        (
            pick(&["bind", "volume", "tmpfs", "npipe", "cluster", "image", ""]),
            pick(&[
                "/srv/stack-1/data",
                "/srv/stack-1/data/db",
                "/srv/stack-1/data/../../etc",
                "/srv/stack-1/database",
                "/srv/stack-1",
                "/etc",
                "/",
                "..",
                "named",
                "",
                "/srv/stack-1/data/..",
                "/srv/stack-10/data",
                "/srv/stack-1/data/a/../b",
            ]),
        )
            .prop_map(|(t, s)| json!({"type": t, "source": s, "target": "/d"}))
    }

    /// A service built from allowed and dangerous keys with arbitrary values.
    fn service() -> impl Strategy<Value = Value> {
        let keys: Vec<&'static str> = SERVICE_KEYS.iter().chain(DANGEROUS).copied().collect();
        (
            prop::collection::btree_map(prop::sample::select(keys), any_json(), 0..6),
            prop::option::of(prop::collection::vec(port(), 0..3)),
            prop::option::of(prop::collection::vec(mount(), 0..4)),
            prop::option::of(pick(&["nginx:1", ""])),
        )
            .prop_map(|(m, ports, vols, image)| {
                let mut o: Map<String, Value> =
                    m.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
                if let Some(p) = ports {
                    o.insert("ports".into(), Value::Array(p));
                }
                if let Some(v) = vols {
                    o.insert("volumes".into(), Value::Array(v));
                }
                if let Some(i) = image {
                    o.insert("image".into(), json!(i));
                }
                Value::Object(o)
            })
    }

    fn model() -> impl Strategy<Value = Value> {
        (
            prop::collection::btree_map("[a-z]{1,4}", service(), 0..3),
            prop::collection::btree_map(
                pick(&[
                    "name", "services", "volumes", "networks", "secrets", "configs", "include",
                    "x-a",
                ]),
                any_json(),
                0..4,
            ),
        )
            .prop_map(|(svcs, top)| {
                let mut o: Map<String, Value> = top.into_iter().collect();
                o.insert("services".into(), Value::Object(svcs.into_iter().collect()));
                Value::Object(o)
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        /// Any JSON at all: an Ok or an Err, never a panic.
        #[test]
        fn lint_never_panics_on_arbitrary_json(v in any_json(), host in any::<bool>()) {
            let _ = lint_model_opts(&v, Path::new(DIR), host);
            let _ = published_ports(&v);
        }

        /// If the lint says Ok, none of the dangerous things is in the model.
        #[test]
        fn lint_ok_means_no_dangerous_setting(m in model()) {
            if lint_model(&m, Path::new(DIR)).is_ok() {
                for k in m.as_object().unwrap().keys() {
                    prop_assert!(["name", "services", "volumes", "networks"].contains(&k.as_str()) || k.starts_with("x-"), "top-level {k}");
                }
                for (name, s) in m["services"].as_object().unwrap() {
                    let s = s.as_object().unwrap();
                    for (k, v) in s {
                        if v.is_null() || k.starts_with("x-") { continue; }
                        prop_assert!(!DANGEROUS.contains(&k.as_str()), "{name}: {k} passed");
                    }
                    prop_assert!(s.get("image").and_then(Value::as_str).is_some_and(|i| !i.is_empty()));
                    for p in s.get("ports").and_then(Value::as_array).into_iter().flatten() {
                        prop_assert_eq!(p.get("host_ip").and_then(Value::as_str), Some("127.0.0.1"));
                    }
                    for v in s.get("volumes").and_then(Value::as_array).into_iter().flatten() {
                        let t = v.get("type").and_then(Value::as_str).unwrap_or("");
                        prop_assert!(["bind", "volume", "tmpfs"].contains(&t), "mount type {t}");
                        if t == "bind" {
                            let src = v.get("source").and_then(Value::as_str).unwrap_or("");
                            let ok = (src == "/srv/stack-1/data" || src.starts_with("/srv/stack-1/data/"))
                                && !src.split('/').any(|p| p == "..");
                            prop_assert!(ok, "bind source {src}");
                        }
                    }
                }
            }
        }

        /// The raw-text gate: no spelling of a file-reading key gets through, whatever the
        /// quoting, spacing, nesting or JSON-style syntax around it.
        #[test]
        fn precheck_blocks_file_readers_in_any_spelling(
            idx in 0..FILE_READERS.len(), quote in 0u8..3, gap in 0usize..3,
            json_style in any::<bool>(), nest in any::<bool>(),
        ) {
            let key = FILE_READERS[idx].trim_end_matches(':');
            let q = ["", "\"", "'"][quote as usize];
            let sp = " ".repeat(gap);
            let text = if json_style {
                let inner = format!("{{{q}{key}{q}{sp}: [\"/etc/x.yml\"]}}");
                if nest { format!("{{\"services\":{{\"web\":{{\"image\":\"nginx:1\",\"k\":{inner}}}}}}}") } else { inner }
            } else {
                let line = format!("{q}{key}{q}{sp}: [/etc/x.yml]");
                if nest { format!("services:\n  web:\n    image: nginx:1\n    {line}\n") } else { format!("{line}\n") }
            };
            prop_assert!(precheck(&text).is_err(), "let through: {text}");
        }

        /// Escapes can spell any key in a double-quoted scalar, so they are refused outright.
        #[test]
        fn precheck_refuses_escaped_keys(idx in 0..FILE_READERS.len(), esc in prop::sample::select(vec!["\\u0069", "\\x69", "\\U00000069"])) {
            let key = FILE_READERS[idx].trim_end_matches(':');
            let text = format!("{{\"{esc}{}\": 1}}", &key[1..]);
            prop_assert!(precheck(&text).is_err(), "let through: {text}");
        }

        #[test]
        fn precheck_never_panics(t in "\\PC{0,200}") { let _ = precheck(&t); }

        /// `.env` text: Ok or Err, and every accepted name is a valid variable name.
        #[test]
        fn parse_env_is_total_and_names_are_clean(t in "\\PC{0,200}") {
            if let Ok(m) = parse_env(&t) {
                for (k, v) in m {
                    prop_assert!(!k.is_empty() && !k.starts_with(|c: char| c.is_ascii_digit()));
                    prop_assert!(k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
                    prop_assert!(!v.chars().any(char::is_control));
                }
            }
        }
    }
}
