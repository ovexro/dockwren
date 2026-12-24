//! What publishing an app needs to know: where the domain's DNS is managed, which addresses
//! this server has, and whether a published name answers. The Public URL page is built from this.

use std::net::{Ipv4Addr, UdpSocket};
use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

use crate::dnslook::View;

/// Stop serving `host` for the app in `dir`, before the app forgets that name: direct HTTPS is
/// turned off, or the tunnel route made for this app is removed with its DNS record. `Err`
/// means the name may still be served, so the caller keeps it. With `apply` false only reports.
pub async fn retire(
    data_dir: &Path,
    instances_root: &Path,
    dir: &Path,
    host: &str,
    apply: bool,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<(), String> {
    if crate::direct::is_direct(dir) {
        if !apply {
            log(&format!("would turn off direct HTTPS for {host}"));
            return Ok(());
        }
        return take_down_direct(data_dir, instances_root, dir, host, log).await;
    }
    // Without Cloudflare settings there is nothing this server can ask or change.
    let Some(settings) = crate::public::Settings::from_env() else {
        return Ok(());
    };
    let service = crate::public::web_port(dir).map(crate::public::service_url);
    crate::public::unexpose(&settings, host, service.as_deref(), false, apply, log).await
}

/// Take down direct HTTPS for `host`, with the DNS record Dockwren made for it.
pub async fn take_down_direct(
    data_dir: &Path,
    instances_root: &Path,
    dir: &Path,
    host: &str,
    log: &mut (dyn FnMut(&str) + Send),
) -> Result<(), String> {
    crate::direct::turn_off(data_dir, instances_root, dir).await?;
    log(&format!("Direct HTTPS for {host} is off."));
    if let Some(token) = crate::public::dns_token() {
        // A domain elsewhere has no record of ours; that is not a failure.
        if let Err(e) = crate::public::remove_address_record(&token, host, log).await
            && !e.starts_with(crate::public::NO_ZONE)
        {
            log(&format!("The DNS record was not removed: {e}"));
        }
    }
    Ok(())
}

/// How the DNS of a host name can be handled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dns {
    /// The connected token manages the domain: Dockwren writes the records itself.
    Auto,
    /// On Cloudflare, no token connected.
    CloudflareNoToken,
    /// On Cloudflare, but the token covers only these domains.
    NotCovered(Vec<String>),
    /// Added to the Cloudflare account, but its name servers are still elsewhere.
    NotDelegated,
    /// Managed by another provider: the user adds the record.
    Elsewhere,
    /// No name servers were found (or they could not be asked).
    Unknown,
}

pub fn classify(host: &str, nameservers: &[String], token_zones: Option<&[String]>) -> Dns {
    let cloudflare = nameservers
        .iter()
        .any(|n| n.ends_with(".ns.cloudflare.com"));
    let covered = token_zones.is_some_and(|z| !crate::public::outside_zones_or_apex(host, z));
    match (cloudflare, covered, token_zones) {
        (true, true, _) => Dns::Auto,
        (true, false, Some(z)) => Dns::NotCovered(z.to_vec()),
        (true, false, None) => Dns::CloudflareNoToken,
        _ if nameservers.is_empty() => Dns::Unknown,
        (false, true, _) => Dns::NotDelegated,
        _ => Dns::Elsewhere,
    }
}

/// The provider's name as the user knows it, from the name servers.
pub fn provider(nameservers: &[String]) -> Option<&'static str> {
    const KNOWN: [(&str, &str); 6] = [
        (".ns.cloudflare.com", "Cloudflare"),
        (".registrar-servers.com", "Namecheap"),
        (".domaincontrol.com", "GoDaddy"),
        (".ovh.net", "OVH"),
        (".porkbun.com", "Porkbun"),
        (".hetzner.com", "Hetzner"),
    ];
    KNOWN
        .iter()
        .find(|(suffix, _)| nameservers.iter().any(|n| n.ends_with(suffix)))
        .map(|k| k.1)
}

/// Where to click to add a record, for the providers whose screens are well known.
pub fn where_to_add(nameservers: &[String]) -> String {
    match provider(nameservers) {
        Some("Namecheap") => {
            "In Namecheap: Domain List, Manage next to the domain, Advanced DNS, Add New Record."
                .into()
        }
        Some("GoDaddy") => {
            "In GoDaddy: My Products, DNS next to the domain, Add New Record.".into()
        }
        Some(p) => format!("Add it in the DNS settings of your {p} account."),
        None if nameservers.is_empty() => {
            "Add it where your domain's DNS is managed (usually where you bought the domain)."
                .into()
        }
        None => format!(
            "Add it in the control panel of whoever runs these name servers: {}.",
            nameservers.join(", ")
        ),
    }
}

/// What goes in a provider's "Name" or "Host" box: the part before the domain, `@` for the
/// domain itself.
pub fn record_label(host: &str, zone: Option<&str>) -> String {
    match zone {
        Some(z) if host == z => "@".to_string(),
        Some(z) => host
            .strip_suffix(z)
            .and_then(|h| h.strip_suffix('.'))
            .unwrap_or(host)
            .to_string(),
        None => host.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Public,
    Lan,
    Tailscale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address {
    pub ip: Ipv4Addr,
    pub kind: Kind,
}

impl Address {
    pub fn private(&self) -> bool {
        self.kind != Kind::Public
    }

    pub fn label(&self) -> String {
        match self.kind {
            Kind::Public => format!("{} (public: anyone on the internet)", self.ip),
            Kind::Lan => format!("{} (your own network only)", self.ip),
            Kind::Tailscale => format!("{} (your Tailscale devices only)", self.ip),
        }
    }
}

fn not_on_the_internet(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || (a == 100 && (64..128).contains(&b))
}

/// The public address as an outside service sees it. `DOCKWREN_PUBLIC_IP` overrides it for
/// servers whose incoming address differs from the outgoing one.
async fn public_ip() -> Option<Ipv4Addr> {
    if let Some(ip) = std::env::var("DOCKWREN_PUBLIC_IP")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return Some(ip);
    }
    let out = Command::new("curl")
        .args(["-sS", "--max-time", "5", "-4", "https://api.ipify.org"])
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// The source address of the default route. Connecting a UDP socket sends nothing.
fn lan_ip() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::from([1, 1, 1, 1]), 53)).ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        std::net::IpAddr::V6(_) => None,
    }
}

/// The address in a line of `ip -4 -o addr show`.
fn parse_ip_addr(out: &str) -> Option<Ipv4Addr> {
    let mut words = out.split_whitespace();
    words.find(|w| *w == "inet")?;
    words.next()?.split('/').next()?.parse().ok()
}

async fn tailscale_ip() -> Option<Ipv4Addr> {
    let out = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "dev", "tailscale0"])
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    parse_ip_addr(&String::from_utf8_lossy(&out.stdout))
}

/// The addresses a DNS record for this server can point at, public first.
pub async fn addresses() -> Vec<Address> {
    let mut v: Vec<Address> = Vec::new();
    if let Some(ip) = public_ip().await {
        v.push(Address {
            ip,
            kind: Kind::Public,
        });
    }
    if let Some(ip) = lan_ip().filter(|ip| not_on_the_internet(*ip)) {
        v.push(Address {
            ip,
            kind: Kind::Lan,
        });
    }
    if let Some(ip) = tailscale_ip().await {
        v.push(Address {
            ip,
            kind: Kind::Tailscale,
        });
    }
    v
}

/// One status line: `state` is the panel's dot colour (running, paused, dead).
pub struct Line {
    pub state: &'static str,
    pub text: String,
}

fn line(state: &'static str, text: String) -> Line {
    Line { state, text }
}

/// HTTP status of `https://host/` asked at `ip`, so a resolver that still remembers "no such
/// name" does not matter. 0 when nothing answered or the certificate is wrong.
async fn http_status(host: &str, ip: Ipv4Addr) -> u16 {
    let out = Command::new("curl")
        .args([
            "-sS",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "--max-time",
            "8",
        ])
        .args(["--resolve", &format!("{host}:443:{ip}")])
        .arg(format!("https://{host}/"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await;
    out.ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0)
}

/// Whether the name is reachable, and why not. Read-only.
pub async fn status(host: &str, view: &View, direct: bool) -> (bool, Vec<Line>) {
    let mut v = Vec::new();
    let Some(&first) = view.a.first() else {
        v.push(line(
            "dead",
            format!("DNS: there is no address record for {host} yet, so nobody can open it."),
        ));
        return (false, v);
    };
    let list: Vec<String> = view.a.iter().map(ToString::to_string).collect();
    v.push(line(
        "running",
        format!("DNS: {host} points at {}.", list.join(", ")),
    ));
    let mut online = true;
    if direct {
        match crate::direct::cert_expiry(host).await {
            Some(d) => v.push(line(
                "running",
                format!("Certificate: valid until {d} (renewed automatically)."),
            )),
            None => {
                online = false;
                v.push(line(
                    "paused",
                    "Certificate: not issued yet. It takes a minute or two after publishing; if it stays like this, look at the log of dockwren-caddy.".to_string(),
                ));
            }
        }
        if !addresses().await.iter().any(|a| view.a.contains(&a.ip)) {
            online = false;
            v.push(line(
                "dead",
                "DNS: that is not an address of this server.".to_string(),
            ));
        }
    }
    // Direct HTTPS is asked on this machine: many routers do not let a server reach its own
    // public address.
    let target = if direct { Ipv4Addr::LOCALHOST } else { first };
    match http_status(host, target).await {
        code @ 100..500 => v.push(line(
            "running",
            format!("https://{host} answers (HTTP {code})."),
        )),
        code => {
            online = false;
            v.push(line(
                "paused",
                if code == 0 {
                    format!("https://{host} does not answer yet.")
                } else {
                    format!("https://{host} answers with an error (HTTP {code}).")
                },
            ));
        }
    }
    (online, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn dns_is_automatic_only_when_cloudflare_serves_a_covered_domain() {
        let cf = names(&["ada.ns.cloudflare.com"]);
        let other = names(&["dns1.registrar-servers.com"]);
        let zones = names(&["example.com"]);
        assert_eq!(classify("a.example.com", &cf, Some(&zones)), Dns::Auto);
        assert_eq!(classify("example.com", &cf, Some(&zones)), Dns::Auto);
        assert_eq!(classify("a.example.com", &cf, None), Dns::CloudflareNoToken);
        assert_eq!(
            classify("a.example.org", &cf, Some(&zones)),
            Dns::NotCovered(zones.clone())
        );
        assert_eq!(
            classify("a.example.com", &other, Some(&zones)),
            Dns::NotDelegated
        );
        assert_eq!(classify("a.example.org", &other, None), Dns::Elsewhere);
        assert_eq!(classify("a.example.org", &[], None), Dns::Unknown);
    }

    #[test]
    fn providers_are_named_from_their_name_servers() {
        assert_eq!(
            provider(&names(&["dns1.registrar-servers.com"])),
            Some("Namecheap")
        );
        assert!(where_to_add(&names(&["dns1.registrar-servers.com"])).contains("Advanced DNS"));
        assert!(where_to_add(&names(&["ns1.example.net"])).contains("ns1.example.net"));
    }

    #[test]
    fn the_record_name_is_relative_to_the_domain() {
        assert_eq!(
            record_label("news.example.com", Some("example.com")),
            "news"
        );
        assert_eq!(record_label("example.com", Some("example.com")), "@");
        assert_eq!(record_label("a.b.example.com", Some("example.com")), "a.b");
        assert_eq!(record_label("a.example.com", None), "a.example.com");
    }

    #[test]
    fn private_ranges_are_not_public() {
        for o in [[10, 0, 0, 1], [192, 168, 1, 2], [100, 100, 0, 1]] {
            assert!(not_on_the_internet(Ipv4Addr::from(o)), "{o:?}");
        }
        assert!(!not_on_the_internet(Ipv4Addr::from([203, 0, 113, 7])));
    }

    #[test]
    fn address_is_read_from_ip_output() {
        let ip = Ipv4Addr::from([100, 90, 1, 2]);
        assert_eq!(
            parse_ip_addr(&format!(
                "5: tailscale0    inet {ip}/32 scope global tailscale0\n"
            )),
            Some(ip)
        );
        assert_eq!(parse_ip_addr(""), None);
    }
}
