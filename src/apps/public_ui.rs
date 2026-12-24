//! Public access (Cloudflare and direct) for an instance.

use super::*;
use crate::publish::{self, Address, Dns};

#[derive(Template)]
#[template(path = "public.html")]
pub(super) struct PublicPage {
    pub(super) instance: String,
    pub(super) hostname: String,
    pub(super) valid: bool,
    pub(super) https_note: bool,
    pub(super) error: Option<String>,
    pub(super) saved: bool,
    /// Outcome of a Publish or Check press: (succeeded, step lines).
    pub(super) result: Option<(bool, Vec<String>)>,
    /// Preflight lines for direct HTTPS: (ok, text).
    pub(super) checks: Vec<(bool, String)>,
    /// The tunnel publish failed only because another DNS record uses the name.
    pub(super) offer_replace: bool,
    /// The same for direct HTTPS: (address, DNS challenge) to repeat with "replace".
    pub(super) replace_direct: Option<(String, bool)>,
}

pub(super) fn public_page(
    apps: &Apps,
    name: &str,
    hostname: String,
    error: Option<String>,
    saved: bool,
) -> PublicPage {
    let https_note = std::fs::read_to_string(apps.root.join(name).join("state.toml"))
        .ok()
        .and_then(|s| toml::from_str::<InstanceState>(&s).ok())
        .and_then(|st| {
            apps.template(&st.template)
                .map(|t| t.manifest.app.needs_public_https)
        })
        .unwrap_or(false);
    PublicPage {
        instance: name.to_string(),
        valid: crate::public::valid_hostname(&hostname),
        hostname,
        https_note,
        error,
        saved,
        result: None,
        checks: Vec::new(),
        offer_replace: false,
        replace_direct: None,
    }
}

fn data_dir(apps: &Apps) -> PathBuf {
    apps.root.parent().unwrap_or(&apps.root).to_path_buf()
}

/// Where the host's DNS is, and what the connected Cloudflare token covers.
/// The third value is why the connected token could not be used, when it could not.
async fn detect(host: &str) -> (crate::dnslook::View, Dns, Option<String>) {
    let view = crate::dnslook::view(host).await;
    let (zones, problem) = match crate::public::dns_token() {
        Some(t) => match crate::public::zone_names(&t).await {
            Ok(z) => (Some(z), None),
            Err(e) => (None, Some(e)),
        },
        None => (None, None),
    };
    let dns = publish::classify(host, &view.nameservers, zones.as_deref());
    (view, dns, problem)
}

/// Everything below the hostname box: the two ways to publish, with the steps for this
/// domain's DNS provider only. Loaded after the page, because it asks the internet.
#[derive(Template)]
#[template(path = "public_plan.html")]
struct PublicPlan {
    instance: String,
    hostname: String,
    port: Option<u16>,
    zone: String,
    provider: String,
    /// "auto", "notoken", "tokenerror", "notcovered", "notdelegated", "elsewhere" or "unknown".
    case: &'static str,
    zones: String,
    token_problem: String,
    tunnel_ready: bool,
    direct: bool,
    /// Offered address choices: (value, label); private ones only when Dockwren writes DNS.
    addresses: Vec<(String, String)>,
    public_ip: String,
    label: String,
    where_to_add: String,
}

fn plan_for(
    instance: &str,
    host: &str,
    view: &crate::dnslook::View,
    dns: &Dns,
    addresses: &[Address],
) -> PublicPlan {
    let auto = *dns == Dns::Auto;
    let (case, zones) = match dns {
        Dns::Auto => ("auto", String::new()),
        Dns::CloudflareNoToken => ("notoken", String::new()),
        Dns::NotCovered(z) => ("notcovered", z.join(", ")),
        Dns::NotDelegated => ("notdelegated", String::new()),
        Dns::Elsewhere => ("elsewhere", String::new()),
        Dns::Unknown => ("unknown", String::new()),
    };
    PublicPlan {
        instance: instance.to_string(),
        hostname: host.to_string(),
        port: None,
        zone: view.zone.clone().unwrap_or_default(),
        provider: publish::provider(&view.nameservers)
            .map_or_else(|| view.nameservers.join(", "), str::to_string),
        case,
        zones,
        token_problem: String::new(),
        tunnel_ready: false,
        direct: false,
        addresses: addresses
            .iter()
            .filter(|a| auto || !a.private())
            .map(|a| (a.ip.to_string(), a.label()))
            .collect(),
        public_ip: addresses
            .iter()
            .find(|a| !a.private())
            .map(|a| a.ip.to_string())
            .unwrap_or_default(),
        label: publish::record_label(host, view.zone.as_deref()),
        where_to_add: publish::where_to_add(&view.nameservers),
    }
}

pub async fn public_plan(
    State(apps): State<Apps>,
    Path(name): Path<String>,
) -> Result<Html<String>, StatusCode> {
    known_instance(&apps, &name)?;
    let dir = apps.root.join(&name);
    let Some(host) = crate::public::read(&dir) else {
        return Ok(Html(String::new()));
    };
    let ((view, dns, problem), addresses) = tokio::join!(detect(&host), publish::addresses());
    let mut plan = plan_for(&name, &host, &view, &dns, &addresses);
    if let Some(p) = problem.filter(|_| dns == Dns::CloudflareNoToken) {
        plan.case = "tokenerror";
        plan.token_problem = p;
    }
    plan.port = crate::public::web_port(&dir);
    plan.tunnel_ready = dns == Dns::Auto && crate::public::Settings::from_env().is_some();
    plan.direct = crate::direct::is_direct(&dir);
    Ok(render(plan))
}

#[derive(Template)]
#[template(path = "public_status.html")]
struct PublicStatus {
    instance: String,
    lines: Vec<publish::Line>,
    online: bool,
    /// Number of the next automatic check; `None` stops asking.
    next: Option<u32>,
}

/// Automatic checks stop after about ten minutes; "Check again" starts over.
const STATUS_POLLS: u32 = 40;

pub async fn public_status(
    State(apps): State<Apps>,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Html<String>, StatusCode> {
    known_instance(&apps, &name)?;
    let dir = apps.root.join(&name);
    let Some(host) = crate::public::read(&dir) else {
        return Ok(Html(String::new()));
    };
    let n: u32 = q.get("n").and_then(|v| v.parse().ok()).unwrap_or(0);
    let view = crate::dnslook::view(&host).await;
    let (online, lines) = publish::status(&host, &view, crate::direct::is_direct(&dir)).await;
    Ok(render(PublicStatus {
        instance: name,
        lines,
        online,
        next: (!online && n < STATUS_POLLS).then_some(n + 1),
    }))
}

pub(super) fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Warning text when Cloudflare is connected but `host` is under none of its domains.
pub(super) async fn zone_warning_for(host: &str) -> Option<String> {
    if !crate::public::valid_hostname(host) {
        return None;
    }
    let s = crate::public::Settings::from_env()?;
    let zones = crate::public::zone_names(&s.token).await.ok()?;
    crate::public::outside_zones(host, &zones).then(|| {
        format!(
            "Note: {host} is not under any domain this Cloudflare token can manage ({}). It will not be published by itself; open the app's Public URL page after installing to see what to do.",
            zones.join(", ")
        )
    })
}

/// `GET /apps/check-host?PUBLIC_HOST=..`: the install form asks this as the hostname is typed.
pub async fn check_host(Query(q): Query<HashMap<String, String>>) -> Html<String> {
    let host = q.get("PUBLIC_HOST").map(|h| h.trim()).unwrap_or_default();
    Html(match zone_warning_for(host).await {
        Some(w) => format!("<small role=\"alert\">{}</small>", html_escape(&w)),
        None => String::new(),
    })
}

pub async fn public_form(
    State(apps): State<Apps>,
    Path(name): Path<String>,
) -> Result<Html<String>, StatusCode> {
    known_instance(&apps, &name)?;
    let host = crate::public::read(&apps.root.join(&name)).unwrap_or_default();
    Ok(render(public_page(&apps, &name, host, None, false)))
}

pub async fn public_submit(
    State(apps): State<Apps>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Form(values): Form<HashMap<String, String>>,
) -> Result<Html<String>, StatusCode> {
    if !crate::same_origin(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    known_instance(&apps, &name)?;
    let host = values
        .get("hostname")
        .map(|h| h.trim().to_lowercase())
        .unwrap_or_default();
    let dir = apps.root.join(&name);
    let leaving = crate::public::read(&dir)
        .filter(|o| *o != host)
        .filter(|_| host.is_empty() || crate::public::valid_hostname(&host));
    let mut lines: Vec<String> = Vec::new();
    // A new name has not been checked: the old one stops being served first.
    if let Some(old) = leaving {
        let done = publish::retire(&data_dir(&apps), &apps.root, &dir, &old, true, &mut |s| {
            lines.push(s.to_string())
        })
        .await;
        if let Err(e) = done {
            lines.push(e);
            lines.push(format!(
                "The hostname is still {old}: try again. If Cloudflare cannot be reached any more, disconnect it first to change the name without cleaning up there."
            ));
            let mut page = public_page(&apps, &name, old, None, false);
            page.result = Some((false, lines));
            return Ok(render(page));
        }
    }
    let error = crate::public::write(&dir, &host).err();
    let saved = error.is_none();
    if saved {
        crate::audit::record("app.hostname", &format!("{name} -> {host}"));
    }
    let mut page = public_page(&apps, &name, host, error, saved);
    page.result = (!lines.is_empty()).then_some((true, lines));
    Ok(render(page))
}

// ---- Cloudflare connection (paste a token) -----------------------------

#[derive(Template)]
#[template(path = "cloudflare.html")]
pub(super) struct CloudflarePanel {
    pub(super) env_managed: bool,
    pub(super) has_token: bool,
    pub(super) problem: Option<String>,
    pub(super) zones: Vec<String>,
    pub(super) tunnel_name: Option<String>,
    pub(super) choose: Vec<(String, String)>,
    pub(super) dns_only: bool,
    pub(super) message: Option<(bool, String)>,
}

/// Why a token without tunnel rights cannot take over from one that publishes through a tunnel.
const TUNNEL_RIGHT_MISSING: &str = "this server publishes through a Cloudflare Tunnel, and this token cannot manage it: add Account / Cloudflare Tunnel / Edit, or press Disconnect first.";

pub(super) async fn cloudflare_panel(message: Option<(bool, String)>) -> CloudflarePanel {
    let env = crate::public::Settings::from_environment();
    let saved = crate::public::load_saved();
    let (token, tunnel) = match &env {
        Some(e) => (Some(e.token.clone()), Some(e.tunnel.clone())),
        None => (saved.token.clone(), saved.tunnel.clone()),
    };
    let mut p = CloudflarePanel {
        env_managed: env.is_some(),
        has_token: token.is_some(),
        problem: None,
        zones: Vec::new(),
        tunnel_name: None,
        choose: Vec::new(),
        dns_only: false,
        message,
    };
    if let Some(t) = token {
        match crate::public::probe(&t).await {
            Ok(probe)
                if probe.tunnels_denied && tunnel.as_deref().is_some_and(|t| !t.is_empty()) =>
            {
                p.problem = Some(TUNNEL_RIGHT_MISSING.to_string());
            }
            Ok(probe) => {
                p.dns_only = probe.tunnels_denied;
                p.zones = probe.zones;
                match tunnel.filter(|id| !id.is_empty()) {
                    Some(id) => {
                        p.tunnel_name = Some(
                            probe
                                .tunnels
                                .iter()
                                .find(|(i, _)| *i == id)
                                .map_or(id, |(_, n)| n.clone()),
                        )
                    }
                    None => p.choose = probe.tunnels,
                }
            }
            Err(e) => p.problem = Some(e),
        }
    }
    p
}

pub async fn cloudflare_show() -> Html<String> {
    render(cloudflare_panel(None).await)
}

pub async fn cloudflare_connect(
    headers: HeaderMap,
    Form(values): Form<HashMap<String, String>>,
) -> Result<Html<String>, StatusCode> {
    if !crate::same_origin(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    let token = values.get("token").map(|t| t.trim()).unwrap_or_default();
    let msg = if crate::public::Settings::from_environment().is_some() {
        (
            false,
            "Cloudflare is configured by the server environment; change it there.".to_string(),
        )
    } else if !crate::public::valid_token(token) {
        (
            false,
            "That does not look like a token: paste only the token text, no spaces.".to_string(),
        )
    } else {
        match crate::public::probe(token).await {
            Err(e) => (false, e),
            Ok(p)
                if p.tunnels_denied
                    && crate::public::load_saved()
                        .tunnel
                        .is_some_and(|t| !t.is_empty()) =>
            {
                (false, TUNNEL_RIGHT_MISSING.to_string())
            }
            Ok(p) => {
                let tunnel = (p.tunnels.len() == 1).then(|| p.tunnels[0].0.clone());
                let saved = crate::public::Saved {
                    token: Some(token.to_string()),
                    account: Some(p.account),
                    tunnel,
                };
                match crate::public::save_saved(&saved) {
                    Ok(()) => {
                        crate::audit::record("cloudflare.connect", "token saved");
                        (true, "token accepted and saved on this server.".to_string())
                    }
                    Err(e) => (false, format!("could not save: {e}")),
                }
            }
        }
    };
    Ok(render(cloudflare_panel(Some(msg)).await))
}

pub async fn cloudflare_tunnel(
    headers: HeaderMap,
    Form(values): Form<HashMap<String, String>>,
) -> Result<Html<String>, StatusCode> {
    if !crate::same_origin(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    let id = values.get("tunnel").map(|t| t.trim()).unwrap_or_default();
    let mut saved = crate::public::load_saved();
    let msg = match saved.token.clone() {
        None => (false, "connect a token first".to_string()),
        Some(t) => match crate::public::probe(&t).await {
            Ok(p) if p.tunnels.iter().any(|(i, _)| i == id) => {
                saved.tunnel = Some(id.to_string());
                match crate::public::save_saved(&saved) {
                    Ok(()) => {
                        crate::audit::record("cloudflare.tunnel", "selected");
                        (true, "tunnel selected.".to_string())
                    }
                    Err(e) => (false, format!("could not save: {e}")),
                }
            }
            Ok(_) => (false, "that tunnel is not in your account".to_string()),
            Err(e) => (false, e),
        },
    };
    Ok(render(cloudflare_panel(Some(msg)).await))
}

pub async fn cloudflare_disconnect(headers: HeaderMap) -> Result<Html<String>, StatusCode> {
    if !crate::same_origin(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    let msg = match crate::public::forget_saved() {
        Ok(()) => {
            crate::audit::record("cloudflare.disconnect", "token forgotten");
            (
                true,
                "token forgotten. Apps already published stay online.".to_string(),
            )
        }
        Err(e) => (false, e),
    };
    Ok(render(cloudflare_panel(Some(msg)).await))
}

/// `POST /instances/{name}/public/publish`: wire the saved hostname to the Cloudflare tunnel
/// and show every step plus a clear success or failure line.
pub async fn public_publish(
    State(apps): State<Apps>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Form(values): Form<HashMap<String, String>>,
) -> Result<Html<String>, StatusCode> {
    if !crate::same_origin(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    known_instance(&apps, &name)?;
    let replace_dns = values.get("replace").is_some_and(|v| v == "yes");
    crate::audit::record("app.publish", &name);
    let dir = apps.root.join(&name);
    let host = crate::public::read(&dir).unwrap_or_default();
    let mut lines: Vec<String> = Vec::new();
    let outcome: Result<(), String> = async {
        if host.is_empty() {
            return Err("save a hostname first".to_string());
        }
        let settings = crate::public::Settings::from_env()
            .ok_or("Cloudflare is not connected: open Settings → Cloudflare and paste a token")?;
        let port = crate::public::web_port(&dir).ok_or("this app has no web port to publish")?;
        crate::public::expose(
            &settings,
            &host,
            &crate::public::service_url(port),
            &[],
            true,
            replace_dns,
            &mut |s| lines.push(s.to_string()),
        )
        .await?;
        // One method per name: the tunnel took over.
        if crate::direct::is_direct(&dir) {
            crate::direct::turn_off(&data_dir(&apps), &apps.root, &dir).await?;
            lines.push(format!("Direct HTTPS for {host} is off."));
        }
        Ok(())
    }
    .await;
    let mut page = public_page(&apps, &name, host.clone(), None, false);
    page.result = Some(match outcome {
        Ok(()) => {
            lines.push(
                "Cloudflare is set up. The status below shows when the address answers."
                    .to_string(),
            );
            (true, lines)
        }
        Err(e) => {
            page.offer_replace = e.starts_with(crate::public::DNS_CONFLICT);
            lines.push(e);
            if page.offer_replace {
                lines.push("Nothing was changed.".to_string());
            }
            (false, lines)
        }
    });
    Ok(render(page))
}

/// What the direct-HTTPS form asks for.
struct DirectRequest {
    /// Publish (otherwise only check).
    apply: bool,
    address: Option<String>,
    via_dns: bool,
    replace: bool,
}

#[derive(Default)]
struct DirectOutcome {
    ok: bool,
    lines: Vec<String>,
    checks: Vec<(bool, String)>,
    replace: Option<(String, bool)>,
}

fn refused(text: impl Into<String>) -> DirectOutcome {
    DirectOutcome {
        lines: vec![text.into()],
        ..DirectOutcome::default()
    }
}

/// Check everything, and only then change DNS, the tunnel route and Caddy, in that order.
async fn publish_direct(
    apps: &Apps,
    dir: &std::path::Path,
    host: &str,
    req: DirectRequest,
) -> DirectOutcome {
    let ((view, dns, problem), addresses) = tokio::join!(detect(host), publish::addresses());
    if let Some(p) = problem {
        return refused(format!(
            "The connected Cloudflare token could not be used, so nothing was changed: {p}"
        ));
    }
    let chosen = match &req.address {
        Some(a) => addresses.iter().find(|x| x.ip.to_string() == *a),
        None => addresses.iter().find(|x| !x.private()),
    };
    let Some(&chosen) = chosen else {
        return refused(
            "Could not find that address of this server. Check its internet connection and try again.",
        );
    };
    let auto = dns == Dns::Auto;
    if chosen.private() && !auto {
        return refused(
            "A private address needs the certificate through a DNS challenge, which works only with a connected Cloudflare domain.",
        );
    }
    let challenge = auto && (chosen.private() || req.via_dns);
    let port = crate::public::web_port(dir);
    let data = data_dir(apps);
    let target = crate::direct::Target {
        host,
        port,
        ip: chosen.ip,
        dns_challenge: challenge,
        writes_dns: auto,
    };
    let mut out = DirectOutcome::default();
    let mut blocked = false;
    for (good, blocks, text) in crate::direct::preflight(&data, &target, &view).await {
        blocked |= !good && blocks;
        out.checks.push((good, text));
    }

    let token = auto.then(crate::public::dns_token).flatten();
    let tunnel = auto.then(crate::public::Settings::from_env).flatten();
    let tunnel_target = tunnel
        .as_ref()
        .map(|s| format!("{}.cfargotunnel.com", s.tunnel));
    let service = port.map(crate::public::service_url).unwrap_or_default();
    if let Some(token) = &token {
        // Read-only pass: a refusal must change nothing.
        let dns_ok = crate::public::address_record(
            token,
            host,
            chosen.ip,
            tunnel_target.as_deref(),
            req.replace,
            false,
            &mut |_| {},
        )
        .await;
        match dns_ok {
            Ok(true) => out.checks.push((
                true,
                format!("Dockwren will add the DNS record: {host} to {}.", chosen.ip),
            )),
            Ok(false) => out
                .checks
                .push((true, format!("DNS already points at {}.", chosen.ip))),
            Err(e) => {
                blocked = true;
                if e.starts_with(crate::public::DNS_CONFLICT) {
                    out.replace = Some((chosen.ip.to_string(), req.via_dns));
                }
                out.checks.push((false, e));
            }
        }
        if let Some(s) = &tunnel
            && let Err(e) =
                crate::public::release_tunnel(s, host, &service, false, &mut |_| {}).await
        {
            blocked = true;
            out.checks.push((false, e));
        }
    }

    if !req.apply {
        out.ok = !blocked;
        out.lines.push(if blocked {
            "The check found a blocking problem. Nothing was changed.".to_string()
        } else {
            "Check passed. Nothing was changed.".to_string()
        });
        return out;
    }
    if blocked {
        out.lines.push(
            "Not published, and nothing was changed: fix the marked items first.".to_string(),
        );
        return out;
    }
    out.replace = None;
    crate::audit::record("app.direct.on", host);
    let lines = &mut out.lines;
    let mut created = false;
    let result: Result<(), String> = async {
        if let Some(token) = &token {
            created = crate::public::address_record(
                token,
                host,
                chosen.ip,
                tunnel_target.as_deref(),
                req.replace,
                true,
                &mut |s| lines.push(s.to_string()),
            )
            .await?;
            if let Some(s) = &tunnel {
                crate::public::release_tunnel(s, host, &service, true, &mut |s| {
                    lines.push(s.to_string())
                })
                .await?;
            }
        }
        crate::direct::set_mode(dir, true, challenge)?;
        crate::direct::reconcile(&data, &apps.root).await
    }
    .await;
    match result {
        Ok(()) => {
            out.ok = true;
            out.lines.push(
                "Caddy is set up. The status below shows when the address answers.".to_string(),
            );
        }
        Err(e) => {
            let _ = crate::direct::set_direct(dir, false);
            if created && let Some(token) = &token {
                let _ = crate::public::remove_address_record(token, host, &mut |s| {
                    out.lines.push(s.to_string())
                })
                .await;
            }
            out.lines.push(e);
        }
    }
    out
}

/// `POST /instances/{name}/public/direct`: `action` is `check` (changes nothing), `on`
/// (publish through Caddy with a Let's Encrypt certificate) or `off` (take it down).
pub async fn public_direct(
    State(apps): State<Apps>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Form(values): Form<HashMap<String, String>>,
) -> Result<Html<String>, StatusCode> {
    if !crate::same_origin(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    known_instance(&apps, &name)?;
    let action = values.get("action").map(String::as_str).unwrap_or("check");
    let dir = apps.root.join(&name);
    let host = crate::public::read(&dir).unwrap_or_default();
    let out = if !crate::public::valid_hostname(&host) {
        refused("save a valid hostname first")
    } else if action == "off" {
        crate::audit::record("app.direct.off", &name);
        let mut lines = Vec::new();
        let done = publish::take_down_direct(&data_dir(&apps), &apps.root, &dir, &host, &mut |s| {
            lines.push(s.to_string())
        })
        .await;
        let ok = done.is_ok();
        lines.extend(done.err());
        DirectOutcome {
            ok,
            lines,
            ..DirectOutcome::default()
        }
    } else {
        let req = DirectRequest {
            apply: action == "on",
            address: values.get("address").filter(|a| !a.is_empty()).cloned(),
            via_dns: values.get("via_dns").is_some_and(|v| v == "on"),
            replace: values.get("replace").is_some_and(|v| v == "yes"),
        };
        publish_direct(&apps, &dir, &host, req).await
    };
    let mut page = public_page(&apps, &name, host, None, false);
    page.checks = out.checks;
    page.replace_direct = out.replace;
    page.result = Some((out.ok, out.lines));
    Ok(render(page))
}

#[cfg(test)]
mod cloudflare_page_tests {
    use super::*;

    fn page(has_token: bool, problem: Option<&str>, tunnel: Option<&str>) -> String {
        CloudflarePanel {
            env_managed: false,
            has_token,
            problem: problem.map(String::from),
            zones: vec!["example.org".into(), "example.net".into()],
            tunnel_name: tunnel.map(String::from),
            choose: vec![],
            dns_only: false,
            message: None,
        }
        .render()
        .unwrap()
    }

    #[test]
    fn connected_is_a_status_card_and_the_guide_is_gone() {
        let html = page(true, None, Some("home"));
        assert!(
            html.contains("Connected") && html.contains("example.net") && html.contains("home")
        );
        assert!(
            html.contains(r#"<details class="manage">"#),
            "replace + disconnect sit behind Manage token"
        );
        assert!(!html.contains("How do I get a token") && !html.contains("Connect your domain"));
    }

    #[test]
    fn a_dns_only_token_is_connected_and_not_asked_to_create_a_tunnel() {
        let mut panel = CloudflarePanel {
            env_managed: false,
            has_token: true,
            problem: None,
            zones: vec!["example.org".into()],
            tunnel_name: None,
            choose: vec![],
            dns_only: true,
            message: None,
        };
        let html = panel.render().unwrap();
        assert!(html.contains("Connected") && html.contains("manages DNS only"));
        assert!(!html.contains("No tunnel found"));
        panel.dns_only = false;
        assert!(panel.render().unwrap().contains("No tunnel found"));
    }

    #[test]
    fn not_connected_or_rejected_shows_the_form_and_the_guide() {
        for html in [page(false, None, None), page(true, Some("rejected"), None)] {
            assert!(html.contains("Connect your domain") && html.contains("How do I get a token"));
            assert!(!html.contains(r#"class="manage""#));
        }
        assert!(page(true, Some("rejected"), None).contains("Cloudflare rejected the saved token"));
    }
}
