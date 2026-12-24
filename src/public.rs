//! Public hostnames for apps. The hostname is stored per instance in `public.txt`
//! (not state.toml, which updates rewrite). `expose` wires it up in Cloudflare:
//! a tunnel ingress rule plus a proxied CNAME. It needs a scoped API token, either
//! in the environment or pasted in the web panel (kept in `cloudflare.json`, 0600).

use std::path::Path;
use std::process::Stdio;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

const FILE: &str = "public.txt";

/// Lower-case DNS name with at least two labels, 253 chars max.
pub fn valid_hostname(h: &str) -> bool {
    h.len() <= 253
        && h.split('.').count() >= 2
        && h.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

pub fn read(dir: &Path) -> Option<String> {
    let h = std::fs::read_to_string(dir.join(FILE))
        .ok()?
        .trim()
        .to_string();
    valid_hostname(&h).then_some(h)
}

/// Set (or with an empty string, clear) the hostname.
pub fn write(dir: &Path, host: &str) -> Result<(), String> {
    let path = dir.join(FILE);
    if host.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    if !valid_hostname(host) {
        return Err(
            "not a valid hostname (lower-case letters, digits, hyphens, at least one dot)".into(),
        );
    }
    std::fs::write(&path, format!("{host}\n")).map_err(|e| e.to_string())
}

/// Port the app listens on for its web UI, from the instance `.env`.
pub fn web_port(dir: &Path) -> Option<u16> {
    let env = std::fs::read_to_string(dir.join(".env")).ok()?;
    env.lines()
        .find_map(|l| l.strip_prefix("WEB_PORT="))
        .and_then(|v| v.trim_matches('\'').parse().ok())
}

pub fn service_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Candidate zone names for a hostname, longest first: a.b.c.d -> b.c.d, c.d (never a bare TLD).
fn zone_candidates(host: &str) -> Vec<String> {
    let labels: Vec<&str> = host.split('.').collect();
    (1..labels.len().saturating_sub(1))
        .map(|i| labels[i..].join("."))
        .collect()
}

/// Cloudflare API tokens are letters, digits, `-` and `_`. The token goes inside a quoted line of a
/// curl config, where `"` ends the string and `\n` or `\r` become line breaks, so anything else
/// is refused rather than escaped.
pub fn valid_token(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 200
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Names of the domains the token can see (read-only).
pub async fn zone_names(token: &str) -> Result<Vec<String>, String> {
    let api = Api {
        token: token.to_string(),
    };
    let z = api.call("GET", "/zones?per_page=50", None).await?;
    Ok(z["result"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|z| z["name"].as_str().map(String::from))
        .collect())
}

/// True when no domain in `zones` can hold `host` (so publishing it would fail).
pub fn outside_zones(host: &str, zones: &[String]) -> bool {
    !zone_candidates(host).iter().any(|c| zones.contains(c))
}

/// Like [`outside_zones`], but the domain itself is inside its own zone.
pub fn outside_zones_or_apex(host: &str, zones: &[String]) -> bool {
    !zones.iter().any(|z| z == host) && outside_zones(host, zones)
}

/// New ingress list with a rule for `host` inserted before the catch-all.
/// `Ok(None)` when an identical rule already exists; Err when the hostname
/// is routed somewhere else (we never overwrite).
fn plan_ingress(
    existing: &[Value],
    host: &str,
    service: &str,
) -> Result<Option<Vec<Value>>, String> {
    for r in existing {
        if r.get("hostname").and_then(Value::as_str) == Some(host) {
            return match r.get("service").and_then(Value::as_str) {
                Some(s) if s == service => Ok(None),
                other => Err(format!(
                    "{host} already routes to {} in this tunnel; not overwriting",
                    other.unwrap_or("?")
                )),
            };
        }
    }
    let mut out = existing.to_vec();
    let rule = json!({"hostname": host, "service": service});
    match out.last() {
        Some(last) if last.get("hostname").is_none() => out.insert(out.len() - 1, rule),
        _ => {
            out.push(rule);
            out.push(json!({"service": "http_status:404"}));
        }
    }
    Ok(Some(out))
}

/// Ingress list without the rule for `host`. `None` when there is no such rule.
fn plan_removal(existing: &[Value], host: &str) -> Option<Vec<Value>> {
    let out: Vec<Value> = existing
        .iter()
        .filter(|r| r.get("hostname").and_then(Value::as_str) != Some(host))
        .cloned()
        .collect();
    (out.len() != existing.len()).then_some(out)
}

/// Start of the error when no zone of the token holds the name.
pub const NO_ZONE: &str = "no Cloudflare zone found";

struct Api {
    token: String,
}

impl Api {
    /// One Cloudflare API call through curl. The token goes in on stdin as a curl
    /// config, so it never shows up in the process list.
    async fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        if !valid_token(&self.token) {
            return Err("the Cloudflare token has characters a token never has".into());
        }
        let mut cmd = tokio::process::Command::new("curl");
        cmd.args([
            "-sS",
            "--max-time",
            "30",
            "-K",
            "-",
            "-X",
            method,
            "-H",
            "Content-Type: application/json",
        ]);
        if let Some(b) = body {
            cmd.args(["--data-binary", &b.to_string()]);
        }
        cmd.arg(format!("https://api.cloudflare.com/client/v4{path}"));
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("cannot run curl: {e}"))?;
        let cfg = format!("header = \"Authorization: Bearer {}\"\n", self.token);
        child
            .stdin
            .take()
            .unwrap()
            .write_all(cfg.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let out = child.wait_with_output().await.map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "curl: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let v: Value =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("bad API response: {e}"))?;
        if v["success"].as_bool() != Some(true) {
            let msg = v["errors"][0]["message"]
                .as_str()
                .unwrap_or("unknown error");
            return Err(format!("Cloudflare {method} {path}: {msg}"));
        }
        Ok(v)
    }

    /// (id, name) of the zone in this account that holds `host`.
    async fn zone_of(&self, host: &str) -> Result<(String, String), String> {
        for cand in zone_candidates(host) {
            let r = self
                .call("GET", &format!("/zones?name={cand}"), None)
                .await?;
            if let Some(z) = r["result"][0]["id"].as_str() {
                return Ok((z.to_string(), cand));
            }
        }
        Err(format!("{NO_ZONE} for {host} (does the token cover it?)"))
    }

    async fn records(&self, zone_id: &str, host: &str) -> Result<Vec<Value>, String> {
        let r = self
            .call(
                "GET",
                &format!("/zones/{zone_id}/dns_records?name={host}"),
                None,
            )
            .await?;
        Ok(r["result"].as_array().cloned().unwrap_or_default())
    }

    async fn delete_record(&self, zone_id: &str, record: &Value) -> Result<(), String> {
        let id = record["id"].as_str().ok_or("DNS record without an id")?;
        self.call(
            "DELETE",
            &format!("/zones/{zone_id}/dns_records/{id}"),
            None,
        )
        .await
        .map(|_| ())
    }
}

/// Comment on the address records direct HTTPS creates, so they are recognised as ours.
pub const DIRECT_COMMENT: &str = "Dockwren direct HTTPS";

fn is_direct_record(r: &Value) -> bool {
    r["comment"] == DIRECT_COMMENT && matches!(r["type"].as_str(), Some("A" | "AAAA"))
}

fn describe(r: &Value) -> String {
    format!(
        "{} {}",
        r["type"].as_str().unwrap_or("?"),
        r["content"].as_str().unwrap_or("?")
    )
}

fn conflict(host: &str, records: &[&Value]) -> String {
    let list: Vec<String> = records.iter().map(|r| describe(r)).collect();
    format!(
        "{DNS_CONFLICT}{host} already exists ({}); not overwriting",
        list.join(", ")
    )
}

/// What has to change so that `host` is one DNS-only A record to `ip`.
#[derive(Debug)]
struct AddressPlan<'a> {
    delete: Vec<&'a Value>,
    create: bool,
}

/// Only address records (A, AAAA, CNAME) matter: TXT, MX and the like live beside an A record.
/// Records we made (our comment, or a CNAME to our tunnel) are changed freely; anything else
/// only with `replace`.
fn plan_address<'a>(
    records: &'a [Value],
    host: &str,
    ip: &str,
    tunnel_target: Option<&str>,
    replace: bool,
) -> Result<AddressPlan<'a>, String> {
    let address: Vec<&Value> = records
        .iter()
        .filter(|r| matches!(r["type"].as_str(), Some("A" | "AAAA" | "CNAME")))
        .collect();
    let good = |r: &Value| r["type"] == "A" && r["content"] == ip && r["proxied"] != true;
    let ours = |r: &Value| {
        is_direct_record(r)
            || (r["type"] == "CNAME" && tunnel_target.is_some_and(|t| r["content"] == t))
    };
    let foreign: Vec<&Value> = address
        .iter()
        .copied()
        .filter(|r| !good(r) && !ours(r))
        .collect();
    if !foreign.is_empty() && !replace {
        return Err(conflict(host, &foreign));
    }
    let keep = address.iter().copied().find(|r| good(r));
    Ok(AddressPlan {
        delete: address
            .iter()
            .copied()
            .filter(|r| keep.is_none_or(|k| !std::ptr::eq(k, *r)))
            .collect(),
        create: keep.is_none(),
    })
}

/// Make `host` a DNS-only A record to `ip`. With `apply` false only reads and reports.
/// Returns true when a record was (or would be) created.
pub async fn address_record(
    token: &str,
    host: &str,
    ip: std::net::Ipv4Addr,
    tunnel_target: Option<&str>,
    replace: bool,
    apply: bool,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<bool, String> {
    let api = Api {
        token: token.to_string(),
    };
    let (zone_id, _) = api.zone_of(host).await?;
    let records = api.records(&zone_id, host).await?;
    let ip = ip.to_string();
    let plan = plan_address(&records, host, &ip, tunnel_target, replace)?;
    for r in &plan.delete {
        if apply {
            log(&format!("DNS: remove old record {host} -> {}", describe(r)));
            api.delete_record(&zone_id, r).await?;
        }
    }
    if !apply {
        return Ok(plan.create);
    }
    if plan.create {
        log(&format!("DNS: add A record {host} -> {ip} (DNS only)"));
        let body = json!({"type": "A", "name": host, "content": ip, "proxied": false, "comment": DIRECT_COMMENT});
        api.call(
            "POST",
            &format!("/zones/{zone_id}/dns_records"),
            Some(&body),
        )
        .await?;
    } else {
        log(&format!("DNS: {host} already points at {ip}"));
    }
    Ok(plan.create)
}

/// Delete the address record direct HTTPS made for `host`; records made by hand stay.
pub async fn remove_address_record(
    token: &str,
    host: &str,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<(), String> {
    let api = Api {
        token: token.to_string(),
    };
    let (zone_id, _) = api.zone_of(host).await?;
    for r in api.records(&zone_id, host).await? {
        if is_direct_record(&r) {
            log(&format!("DNS: remove {host} -> {}", describe(&r)));
            api.delete_record(&zone_id, &r).await?;
        }
    }
    Ok(())
}

/// Drop the tunnel route for `host` before it is published directly. A route that leads to
/// something else than `service` was not made for this app and stops the switch.
pub async fn release_tunnel(
    s: &Settings,
    host: &str,
    service: &str,
    apply: bool,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<(), String> {
    let api = Api {
        token: s.token.clone(),
    };
    let cfg_path = format!(
        "/accounts/{}/cfd_tunnel/{}/configurations",
        s.account, s.tunnel
    );
    let cur = api.call("GET", &cfg_path, None).await?;
    let mut config = cur["result"]["config"].clone();
    let existing: Vec<Value> = config["ingress"].as_array().cloned().unwrap_or_default();
    // Same rule test as publishing: refuses a route that goes elsewhere.
    plan_ingress(&existing, host, service)?;
    if let Some(new) = plan_removal(&existing, host)
        && apply
    {
        log(&format!("tunnel route: remove {host}"));
        config["ingress"] = Value::Array(new);
        api.call("PUT", &cfg_path, Some(&json!({"config": config})))
            .await?;
    }
    Ok(())
}

/// Name of the Access application we create for `host`; used to recognise our own on removal.
fn access_name(host: &str) -> String {
    format!("Dockwren: {host}")
}

/// Plausible e-mail address (one `@`, no spaces or quotes); Cloudflare does the real check.
pub fn valid_email(e: &str) -> bool {
    let Some((local, domain)) = e.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.contains('@')
        && !e
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\\')
}

#[derive(Debug, PartialEq, Eq)]
enum AccessPlan {
    Create,
    Present,
}

/// Decide what to do about the Access application for `host`. Never touches one we did not create.
fn plan_access(apps: &[Value], host: &str) -> Result<AccessPlan, String> {
    match apps.iter().find(|a| a["domain"] == host) {
        None => Ok(AccessPlan::Create),
        Some(a) if a["name"] == access_name(host).as_str() => Ok(AccessPlan::Present),
        Some(a) => Err(format!(
            "an Access application ({}) already covers {host}; not touching it",
            a["name"].as_str().unwrap_or("?")
        )),
    }
}

/// Body for a new self-hosted Access application that lets only `emails` in.
fn access_body(host: &str, emails: &[String]) -> Value {
    json!({
        "name": access_name(host),
        "domain": host,
        "type": "self_hosted",
        "session_duration": "24h",
        "policies": [{
            "name": "Owner only",
            "decision": "allow",
            "include": emails.iter().map(|e| json!({"email": {"email": e}})).collect::<Vec<_>>(),
        }],
    })
}

pub struct Settings {
    pub token: String,
    pub account: String,
    pub tunnel: String,
}

impl Settings {
    /// Cloudflare settings: the environment wins; otherwise what was pasted in the panel.
    /// `None` unless token, account and tunnel are all known (opt-in).
    pub fn from_env() -> Option<Self> {
        Self::from_environment().or_else(|| {
            let v = load_saved();
            let get = |x: Option<String>| x.filter(|v| !v.is_empty());
            Some(Self {
                token: get(v.token)?,
                account: get(v.account)?,
                tunnel: get(v.tunnel)?,
            })
        })
    }

    /// Only the process environment (set by the server admin).
    pub fn from_environment() -> Option<Self> {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Some(Self {
            token: get("CLOUDFLARE_API_TOKEN")?,
            account: get("CLOUDFLARE_ACCOUNT_ID")?,
            tunnel: get("DOCKWREN_TUNNEL_ID")?,
        })
    }
}

/// Token for DNS-01 certificates: only the token is needed (no account or tunnel id).
/// The environment wins; otherwise what was pasted in the panel.
pub fn dns_token() -> Option<String> {
    std::env::var("CLOUDFLARE_API_TOKEN")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| load_saved().token.filter(|v| !v.is_empty()))
}

/// What the web panel keeps after the user pastes a token.
#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
pub struct Saved {
    pub token: Option<String>,
    pub account: Option<String>,
    pub tunnel: Option<String>,
}

fn store_path() -> std::path::PathBuf {
    crate::config::Config::from_env()
        .data_dir
        .join("cloudflare.json")
}

pub fn load_saved() -> Saved {
    std::fs::read_to_string(store_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_saved(v: &Saved) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = store_path();
    let tmp = path.with_extension("json.new");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    f.write_all(
        serde_json::to_string(v)
            .map_err(|e| e.to_string())?
            .as_bytes(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

pub fn forget_saved() -> Result<(), String> {
    match std::fs::remove_file(store_path()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// What a token can see.
pub struct Probe {
    pub account: String,
    pub zones: Vec<String>,
    /// (id, name) of remotely managed tunnels in that account.
    pub tunnels: Vec<(String, String)>,
    /// The token has no right to see tunnels: a DNS-only token, enough for direct HTTPS.
    pub tunnels_denied: bool,
}

/// Cloudflare's answer to a call the token has no permission for.
fn denied(error: &str) -> bool {
    ["Authentication error", "Unauthorized", "not authorized"]
        .iter()
        .any(|m| error.contains(m))
}

/// Check a token against Cloudflare: list the domains it covers, find the account and
/// the tunnels. Read-only.
pub async fn probe(token: &str) -> Result<Probe, String> {
    let api = Api {
        token: token.to_string(),
    };
    let z = api
        .call("GET", "/zones?per_page=50", None)
        .await
        .map_err(|e| {
            if e.contains("Invalid") || e.contains("Authentication") {
                "Cloudflare does not accept this token. Copy the whole token again (no spaces) and check it is still active.".to_string()
            } else {
                e
            }
        })?;
    let zones: Vec<Value> = z["result"].as_array().cloned().unwrap_or_default();
    if zones.is_empty() {
        return Err("the token works but covers no domain: add Zone / Zone / Read and pick your domain under Zone Resources".into());
    }
    let account = zones[0]["account"]["id"]
        .as_str()
        .ok_or("could not read the account id from Cloudflare")?
        .to_string();
    let (t, tunnels_denied) = match api
        .call(
            "GET",
            &format!("/accounts/{account}/cfd_tunnel?is_deleted=false&per_page=50"),
            None,
        )
        .await
    {
        Ok(t) => (t, false),
        Err(e) if denied(&e) => (Value::Null, true),
        Err(e) => return Err(e),
    };
    let tunnels = t["result"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|x| x["config_src"].as_str().is_none_or(|c| c == "cloudflare"))
        .filter_map(|x| {
            Some((
                x["id"].as_str()?.to_string(),
                x["name"].as_str()?.to_string(),
            ))
        })
        .collect();
    Ok(Probe {
        account,
        zones: zones
            .iter()
            .filter_map(|z| z["name"].as_str().map(String::from))
            .collect(),
        tunnels,
        tunnels_denied,
    })
}

/// After an install that was given a public hostname: record it and, when Cloudflare
/// settings are configured, publish it. A publishing failure is logged, never fatal
/// (the app is installed and running; `dockwren expose` can be retried).
pub async fn publish_after_install(
    dir: &Path,
    name: &str,
    host: &str,
    log: &mut (dyn FnMut(&str) + Send),
) {
    if let Err(e) = write(dir, host) {
        log(&format!("could not record hostname: {e}"));
        return;
    }
    if crate::direct::is_direct(dir) {
        log(&format!(
            "{host} is published directly: Caddy serves it from this server. Point its DNS record here (the app's Public URL page shows it)."
        ));
        return;
    }
    let Some(settings) = Settings::from_env() else {
        log(&format!(
            "hostname recorded; Cloudflare is not configured here. Publish it with: dockwren expose {name} --yes"
        ));
        return;
    };
    let Some(port) = web_port(dir) else {
        log("this app has no WEB_PORT to publish");
        return;
    };
    log(&format!("publishing https://{host}"));
    let result = expose(
        &settings,
        host,
        &service_url(port),
        &[],
        true,
        false,
        &mut |s| log(&format!("  {s}")),
    )
    .await;
    if let Err(e) = result {
        log(&format!(
            "publishing failed: {e}. The app is installed; retry with: dockwren expose {name} --yes"
        ));
    }
}

/// Start of the error `expose` returns when another DNS record already uses the name;
/// the panel offers "Replace it" when it sees this.
pub const DNS_CONFLICT: &str = "a DNS record for ";

/// Wire `host` to the local `service` through the tunnel. With `apply` false only
/// reads from Cloudflare and reports what would change. `replace_dns` lets it delete
/// the other DNS records under that name (each is logged first) instead of refusing.
#[allow(clippy::too_many_arguments)]
pub async fn expose(
    s: &Settings,
    host: &str,
    service: &str,
    access: &[String],
    apply: bool,
    replace_dns: bool,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<(), String> {
    if !valid_hostname(host) {
        return Err(format!("{host} is not a valid hostname"));
    }
    let api = Api {
        token: s.token.clone(),
    };

    let (zone_id, zone_name) = api.zone_of(host).await?;
    log(&format!("zone {zone_name}"));

    // Everything is read and judged first: a refusal must leave nothing half configured.
    let cfg_path = format!(
        "/accounts/{}/cfd_tunnel/{}/configurations",
        s.account, s.tunnel
    );
    let cur = api.call("GET", &cfg_path, None).await?;
    let mut config = cur["result"]["config"].clone();
    if !config.is_object() {
        config = json!({});
    }
    let existing: Vec<Value> = config["ingress"].as_array().cloned().unwrap_or_default();
    let ingress = plan_ingress(&existing, host, service)?;

    let target = format!("{}.cfargotunnel.com", s.tunnel);
    let records = api.records(&zone_id, host).await?;
    let ours = |r: &Value| r["type"] == "CNAME" && r["content"] == target.as_str();
    let others: Vec<&Value> = records.iter().filter(|r| !ours(r)).collect();
    // A record direct HTTPS made is ours to remove; anything else needs a yes.
    let foreign: Vec<&Value> = others
        .iter()
        .copied()
        .filter(|r| !is_direct_record(r))
        .collect();
    if !foreign.is_empty() && !replace_dns {
        return Err(conflict(host, &foreign));
    }

    let access_plan = if access.is_empty() {
        None
    } else {
        let apps = api
            .call("GET", &format!("/accounts/{}/access/apps", s.account), None)
            .await?;
        let apps: Vec<Value> = apps["result"].as_array().cloned().unwrap_or_default();
        Some(plan_access(&apps, host)?)
    };

    match ingress {
        None => log("tunnel route: already in place"),
        Some(new) => {
            log(&format!("tunnel route: add {host} -> {service}"));
            if apply {
                config["ingress"] = Value::Array(new);
                api.call("PUT", &cfg_path, Some(&json!({"config": config})))
                    .await?;
            }
        }
    }

    // Access goes in before the DNS record so the app is never reachable unprotected.
    match access_plan {
        None => {}
        Some(AccessPlan::Present) => log("Access: application already in place (not changed)"),
        Some(AccessPlan::Create) => {
            log(&format!("Access: only {} may sign in", access.join(", ")));
            if apply {
                api.call(
                    "POST",
                    &format!("/accounts/{}/access/apps", s.account),
                    Some(&access_body(host, access)),
                )
                .await?;
            }
        }
    }

    for r in &others {
        log(&format!("DNS: remove old record {host} -> {}", describe(r)));
        if apply {
            api.delete_record(&zone_id, r).await?;
        }
    }
    if records.iter().any(ours) {
        log("DNS: already points at the tunnel");
    } else {
        log(&format!("DNS: add proxied CNAME {host} -> {target}"));
        if apply {
            let body = json!({"type": "CNAME", "name": host, "content": target, "proxied": true});
            api.call(
                "POST",
                &format!("/zones/{zone_id}/dns_records"),
                Some(&body),
            )
            .await?;
        }
    }
    log(if apply {
        "done"
    } else {
        "dry run only; re-run with --yes to apply"
    });
    Ok(())
}

/// Where a rule for `host` leads when that is not `service`: such a route was not made for
/// this app (`service` is `None` for an app without a web port, which Dockwren never routed).
fn foreign_route(existing: &[Value], host: &str, service: Option<&str>) -> Option<String> {
    existing
        .iter()
        .filter(|r| r["hostname"] == host)
        .find(|r| r["service"].as_str() != service || service.is_none())
        .map(|r| r["service"].as_str().unwrap_or("?").to_string())
}

/// Undo `expose`: drop the CNAME, the tunnel rule and our Access application. A route that
/// leads elsewhere stops everything, and only a CNAME that points at our tunnel is deleted.
/// Without a route nothing is served for this app; `sweep` still removes a leftover CNAME
/// and Access application (an explicit `unexpose`, not a rename).
pub async fn unexpose(
    s: &Settings,
    host: &str,
    service: Option<&str>,
    sweep: bool,
    apply: bool,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<(), String> {
    if !valid_hostname(host) {
        return Err(format!("{host} is not a valid hostname"));
    }
    let api = Api {
        token: s.token.clone(),
    };

    let cfg_path = format!(
        "/accounts/{}/cfd_tunnel/{}/configurations",
        s.account, s.tunnel
    );
    let cur = api.call("GET", &cfg_path, None).await?;
    let mut config = cur["result"]["config"].clone();
    let existing: Vec<Value> = config["ingress"].as_array().cloned().unwrap_or_default();
    if let Some(other) = foreign_route(&existing, host, service) {
        log(&format!(
            "tunnel route: {host} goes to {other}, not made for this app; the route, DNS record and Access are left as they are"
        ));
        return Ok(());
    }
    let new = plan_removal(&existing, host);
    if new.is_none() && !sweep {
        return Ok(());
    }

    // The DNS record goes before the route: as long as the route is there, a repeated run
    // after a failure finds what is left.
    let target = format!("{}.cfargotunnel.com", s.tunnel);
    match api.zone_of(host).await {
        Ok((zone_id, zone_name)) => {
            log(&format!("zone {zone_name}"));
            let records = api.records(&zone_id, host).await?;
            if records.is_empty() {
                log("DNS: no record");
            }
            for rec in &records {
                if rec["type"] == "CNAME" && rec["content"] == target.as_str() {
                    log(&format!("DNS: delete CNAME {host} -> {target}"));
                    if apply {
                        api.delete_record(&zone_id, rec).await?;
                    }
                } else {
                    log(&format!(
                        "DNS: leaving the {} record alone, it does not point at this tunnel",
                        describe(rec)
                    ));
                }
            }
        }
        Err(e) if e.starts_with(NO_ZONE) => log(&format!("DNS: not checked, {e}")),
        Err(e) => return Err(e),
    }

    match new {
        None => log("tunnel route: not present"),
        Some(new) => {
            log(&format!("tunnel route: remove {host}"));
            if apply {
                config["ingress"] = Value::Array(new);
                api.call("PUT", &cfg_path, Some(&json!({"config": config})))
                    .await?;
            }
        }
    }

    // Last, so the app is not exposed unprotected while this runs. A token made without the
    // Access permission (needed only for `--access`) must not fail the whole removal.
    if let Err(e) = remove_access(&api, &s.account, host, apply, log).await {
        log(&format!(
            "Access: not checked ({e}); only matters if you put Access in front of {host}"
        ));
    }
    log(if apply {
        "done"
    } else {
        "dry run only; re-run with --yes to apply"
    });
    Ok(())
}

/// Delete the Access application `expose` made for `host`; any other one stays.
async fn remove_access(
    api: &Api,
    account: &str,
    host: &str,
    apply: bool,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<(), String> {
    let apps = api
        .call("GET", &format!("/accounts/{account}/access/apps"), None)
        .await?;
    let apps: Vec<Value> = apps["result"].as_array().cloned().unwrap_or_default();
    match apps.iter().find(|a| a["domain"] == host) {
        None => log("Access: no application"),
        Some(a) if a["name"] == access_name(host).as_str() => {
            log("Access: delete our application");
            if apply {
                let id = a["id"].as_str().ok_or("Access application has no id")?;
                api.call(
                    "DELETE",
                    &format!("/accounts/{account}/access/apps/{id}"),
                    None,
                )
                .await?;
            }
        }
        Some(a) => log(&format!(
            "Access: leaving {} alone, it is not ours",
            a["name"].as_str().unwrap_or("?")
        )),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_permission_is_told_apart_from_other_failures() {
        assert!(denied(
            "Cloudflare GET /accounts/a/cfd_tunnel: Authentication error"
        ));
        assert!(denied(
            "Cloudflare GET /accounts/a/cfd_tunnel: Unauthorized to access requested resource"
        ));
        assert!(!denied("curl: (28) Operation timed out"));
        assert!(!denied(
            "Cloudflare GET /accounts/a/cfd_tunnel: internal error"
        ));
    }

    #[test]
    fn a_token_cannot_break_out_of_the_curl_config_line() {
        assert!(valid_token("AbC-123_xyz"));
        for bad in ["", "a b", "a\"b", "a\\nb", "a\nb", "a\rb", "a;b", "a=b"] {
            assert!(!valid_token(bad), "{bad:?}");
        }
        assert!(!valid_token(&"a".repeat(201)));
    }

    #[test]
    fn hostnames() {
        for ok in ["vault.example.com", "a-b.c1.dev", "x.y"] {
            assert!(valid_hostname(ok), "{ok}");
        }
        for bad in [
            "",
            "localhost",
            "Vault.example.com",
            "-a.example.com",
            "a..b",
            "a.b.",
            "a b.c",
            "a/b.c",
            "a.b-",
            "é.com",
        ] {
            assert!(!valid_hostname(bad), "{bad}");
        }
        assert!(!valid_hostname(&format!("{}.com", "a".repeat(64))));
    }

    #[test]
    fn hostname_outside_the_token_zones() {
        let z = vec!["example.com".to_string(), "example.dev".to_string()];
        assert!(!outside_zones("blog.example.com", &z));
        assert!(!outside_zones("a.b.example.dev", &z));
        assert!(outside_zones("blog.other.org", &z));
        assert!(outside_zones("notexample.com", &z));
    }

    #[test]
    fn zone_guesses_longest_first_and_skip_tld() {
        assert_eq!(
            zone_candidates("v.app.example.com"),
            ["app.example.com", "example.com"]
        );
        assert_eq!(zone_candidates("vault.example.com"), ["example.com"]);
        assert!(zone_candidates("example.com").is_empty());
    }

    #[test]
    fn ingress_inserted_before_catch_all() {
        let ex = vec![
            json!({"hostname": "panel.x.dev", "service": "http://127.0.0.1:8080"}),
            json!({"service": "http_status:404"}),
        ];
        let new = plan_ingress(&ex, "v.x.dev", "http://127.0.0.1:9000")
            .unwrap()
            .unwrap();
        assert_eq!(new.len(), 3);
        assert_eq!(new[1]["hostname"], "v.x.dev");
        assert_eq!(new[2]["service"], "http_status:404");
        assert_eq!(new[0], ex[0]);
        // empty and catch-all-less lists still end with a catch-all
        let new = plan_ingress(&[], "v.x.dev", "http://127.0.0.1:9000")
            .unwrap()
            .unwrap();
        assert_eq!(new.len(), 2);
        assert!(new[1].get("hostname").is_none());
    }

    #[test]
    fn ingress_idempotent_and_never_overwrites() {
        let ex = vec![
            json!({"hostname": "v.x.dev", "service": "http://127.0.0.1:9000"}),
            json!({"service": "http_status:404"}),
        ];
        assert!(
            plan_ingress(&ex, "v.x.dev", "http://127.0.0.1:9000")
                .unwrap()
                .is_none()
        );
        assert!(
            plan_ingress(&ex, "v.x.dev", "http://127.0.0.1:9001")
                .unwrap_err()
                .contains("not overwriting")
        );
    }

    #[test]
    fn ingress_removal_keeps_the_rest() {
        let ex = vec![
            json!({"hostname": "a.x.dev", "service": "http://127.0.0.1:1"}),
            json!({"hostname": "v.x.dev", "service": "http://127.0.0.1:2"}),
            json!({"service": "http_status:404"}),
        ];
        let new = plan_removal(&ex, "v.x.dev").unwrap();
        assert_eq!(new, vec![ex[0].clone(), ex[2].clone()]);
        assert!(plan_removal(&ex, "gone.x.dev").is_none());
    }

    #[test]
    fn a_route_that_leads_elsewhere_is_not_ours() {
        let ex = vec![
            json!({"hostname": "v.x.dev", "service": "http://127.0.0.1:9000"}),
            json!({"service": "http_status:404"}),
        ];
        let own = Some("http://127.0.0.1:9000");
        assert_eq!(foreign_route(&ex, "v.x.dev", own), None);
        assert_eq!(foreign_route(&ex, "gone.x.dev", own), None);
        for other in [Some("http://127.0.0.1:9001"), None] {
            assert_eq!(
                foreign_route(&ex, "v.x.dev", other).as_deref(),
                Some("http://127.0.0.1:9000")
            );
        }
        // One path of the name leading elsewhere is enough to keep everything.
        let two = vec![
            ex[0].clone(),
            json!({"hostname": "v.x.dev", "path": "/api", "service": "http://127.0.0.1:1"}),
        ];
        assert!(foreign_route(&two, "v.x.dev", own).is_some());
    }

    #[test]
    fn access_plan_never_touches_foreign_apps() {
        let ours = json!({"name": "Dockwren: a.example.com", "domain": "a.example.com"});
        let foreign = json!({"name": "Hand made", "domain": "b.example.com"});
        assert_eq!(plan_access(&[], "a.example.com"), Ok(AccessPlan::Create));
        assert_eq!(
            plan_access(&[ours.clone(), foreign.clone()], "a.example.com"),
            Ok(AccessPlan::Present)
        );
        assert!(plan_access(&[foreign], "b.example.com").is_err());
    }

    #[test]
    fn access_body_lists_each_email() {
        let b = access_body(
            "a.example.com",
            &["x@example.com".into(), "y@example.com".into()],
        );
        assert_eq!(b["domain"], "a.example.com");
        assert_eq!(b["policies"][0]["decision"], "allow");
        assert_eq!(
            b["policies"][0]["include"][1]["email"]["email"],
            "y@example.com"
        );
    }

    fn record(kind: &str, content: &str, proxied: bool, comment: Option<&str>) -> Value {
        json!({"id": "r", "type": kind, "content": content, "proxied": proxied, "comment": comment})
    }

    #[test]
    fn a_txt_record_does_not_block_an_address_record() {
        let r = [
            record("TXT", "verify=1", false, None),
            record("MX", "mail", false, None),
        ];
        let p = plan_address(&r, "a.example.com", "203.0.113.7", None, false).unwrap();
        assert!(p.create && p.delete.is_empty());
    }

    #[test]
    fn a_matching_address_is_kept_and_a_foreign_one_needs_replace() {
        let good = [record("A", "203.0.113.7", false, None)];
        let p = plan_address(&good, "a.example.com", "203.0.113.7", None, false).unwrap();
        assert!(!p.create && p.delete.is_empty());
        for other in [
            record("A", "198.51.100.1", false, None),
            record("A", "203.0.113.7", true, None),
            record("CNAME", "elsewhere.example.net", false, None),
        ] {
            let r = [other, record("TXT", "keep", false, None)];
            let e = plan_address(&r, "a.example.com", "203.0.113.7", None, false).unwrap_err();
            assert!(e.starts_with(DNS_CONFLICT) && !e.contains("TXT"), "{e}");
            let p = plan_address(&r, "a.example.com", "203.0.113.7", None, true).unwrap();
            assert!(p.create && p.delete.len() == 1);
        }
    }

    #[test]
    fn our_own_records_are_changed_without_asking() {
        for ours in [
            record("A", "198.51.100.1", false, Some(DIRECT_COMMENT)),
            record("CNAME", "t1.cfargotunnel.com", true, None),
        ] {
            let r = [ours];
            let p = plan_address(
                &r,
                "a.example.com",
                "203.0.113.7",
                Some("t1.cfargotunnel.com"),
                false,
            )
            .unwrap();
            assert!(p.create && p.delete.len() == 1);
        }
    }

    #[test]
    fn a_conflict_names_every_record() {
        let a = record("TXT", "x", false, None);
        let b = record("MX", "mail", false, None);
        let e = conflict("a.example.com", &[&a, &b]);
        assert!(e.contains("(TXT x, MX mail)"), "{e}");
    }

    #[test]
    fn emails() {
        assert!(valid_email("a@b.co"));
        for bad in ["", "a", "a@b", "@b.co", "a@@b.co", "a b@c.de", "a\"@b.co"] {
            assert!(!valid_email(bad), "{bad}");
        }
    }

    #[test]
    fn store_roundtrip() {
        let d =
            std::env::temp_dir().join(format!("dockwren-pub-{}", crate::auth::generate_password()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(read(&d), None);
        write(&d, "v.example.com").unwrap();
        assert_eq!(read(&d).as_deref(), Some("v.example.com"));
        assert!(write(&d, "Bad Host").is_err());
        write(&d, "").unwrap();
        assert_eq!(read(&d), None);
        write(&d, "").unwrap();
        std::fs::write(d.join(".env"), "A_PORT=1\nWEB_PORT='9000'\n").unwrap();
        assert_eq!(web_port(&d), Some(9000));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
