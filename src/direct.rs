//! Direct HTTPS: publish an app without Cloudflare. One Caddy container (project
//! `dockwren-caddy`, host networking) owns ports 80/443, gets Let's Encrypt certificates over
//! HTTP-01 and reverse-proxies each hostname to the app's `127.0.0.1:WEB_PORT`.
//!
//! The mode is per instance (`public-mode.txt` holds `direct`; no file means the Cloudflare
//! tunnel path). The Caddyfile is always regenerated from the instances in direct mode, so the
//! instance folders stay the single source of truth. Certificates live in `data/caddy/data`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::process::Command;

const MODE_FILE: &str = "public-mode.txt";
pub const IMAGE: &str = "caddy:2.11.9-alpine";
const CONTAINER: &str = "dockwren-caddy";
const PLUGIN: &str = "github.com/caddy-dns/cloudflare@v0.2.4";
const CF_IMAGE: &str = "dockwren-caddy-cf:2.11.9";
const ADMIN_SOCK: &str = "unix//config/admin.sock";

/// True when the instance is published directly (not through the tunnel).
pub fn is_direct(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(MODE_FILE))
        .is_ok_and(|s| matches!(s.trim(), "direct" | "direct-dns"))
}

/// True when the certificate is obtained with the DNS challenge (Cloudflare) instead of HTTP-01.
pub fn is_dns(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(MODE_FILE)).is_ok_and(|s| s.trim() == "direct-dns")
}

pub fn set_direct(dir: &Path, on: bool) -> Result<(), String> {
    set_mode(dir, on, false)
}

pub fn set_mode(dir: &Path, on: bool, dns: bool) -> Result<(), String> {
    let p = dir.join(MODE_FILE);
    if on {
        let text = if dns { "direct-dns\n" } else { "direct\n" };
        std::fs::write(&p, text).map_err(|e| format!("cannot write {}: {e}", p.display()))
    } else {
        match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("cannot remove {}: {e}", p.display())),
        }
    }
}

pub fn caddy_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("caddy")
}

/// One published hostname: name, local port, certificate by DNS challenge.
pub type Entry = (String, u16, bool);

/// Caddyfile for the given entries. Hostnames are validated by
/// `public::valid_hostname` before they get here, so they cannot inject Caddyfile syntax.
pub fn caddyfile(entries: &[Entry]) -> String {
    let mut out = format!("{{\n\tadmin {ADMIN_SOCK}\n}}\n");
    for (host, port, dns) in entries {
        let tls = if *dns {
            "\ttls {\n\t\tdns cloudflare {env.CLOUDFLARE_API_TOKEN}\n\t\tresolvers 1.1.1.1 1.0.0.1\n\t}\n"
        } else {
            ""
        };
        out.push_str(&format!(
            "\n{host} {{\n{tls}\treverse_proxy 127.0.0.1:{port}\n}}\n"
        ));
    }
    out
}

fn dockerfile() -> String {
    format!(
        "FROM caddy:2.11.9-builder-alpine AS build\nRUN xcaddy build --with {PLUGIN}\nFROM caddy:2.11.9-alpine\nCOPY --from=build /usr/bin/caddy /usr/bin/caddy\n"
    )
}

fn compose_yaml(dir: &Path, dns: bool) -> String {
    let image = if dns {
        format!("{CF_IMAGE}\n    build: {}", dir.display())
    } else {
        IMAGE.to_string()
    };
    let env = if dns {
        format!("    env_file: {}/cloudflare.env\n", dir.display())
    } else {
        String::new()
    };
    format!(
        "name: dockwren-caddy\nservices:\n  caddy:\n    image: {image}\n{env}    container_name: {CONTAINER}\n    network_mode: host\n    restart: unless-stopped\n    volumes:\n      - {d}/Caddyfile:/etc/caddy/Caddyfile:ro\n      - {d}/data:/data\n      - {d}/config:/config\n    logging:\n      driver: json-file\n      options:\n        max-size: \"10m\"\n        max-file: \"3\"\n",
        d = dir.display()
    )
}

async fn docker(data_dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("docker");
    if std::env::var_os("DOCKER_CONFIG").is_none() {
        cmd.env("DOCKER_CONFIG", data_dir.join("docker-config"));
    }
    let out = cmd
        .args(args)
        .output()
        .await
        .map_err(|e| format!("cannot run docker: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = err.lines().rev().take(6).collect();
        Err(tail.into_iter().rev().collect::<Vec<_>>().join("\n"))
    }
}

/// Hostnames and ports of every instance in direct mode, sorted by hostname.
pub fn collect(instances_root: &Path) -> Vec<Entry> {
    let mut v: Vec<Entry> = std::fs::read_dir(instances_root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let dir = e.path();
            if !is_direct(&dir) {
                return None;
            }
            let host = crate::public::read(&dir)?;
            let port = crate::public::web_port(&dir)?;
            Some((host, port, is_dns(&dir)))
        })
        .collect();
    v.sort();
    v.dedup_by(|a, b| a.0 == b.0);
    v
}

/// Make Caddy match the instances: write the files, start (or reload, or remove) the container.
pub async fn reconcile(data_dir: &Path, instances_root: &Path) -> Result<(), String> {
    let entries = collect(instances_root);
    let dir = caddy_dir(data_dir);
    let compose = dir.join("compose.yaml");
    if entries.is_empty() {
        if compose.is_file() {
            docker(
                data_dir,
                &["compose", "-f", &compose.display().to_string(), "down"],
            )
            .await?;
        }
        // Nothing is published: keep no copy of the token (the panel can be told to forget it).
        // The compose file goes too: it names the env file, so it cannot be used without it.
        for name in ["compose.yaml", "cloudflare.env"] {
            let path = dir.join(name);
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("cannot remove {}: {e}", path.display()));
                }
                _ => {}
            }
        }
        return Ok(());
    }
    for sub in ["data", "config"] {
        std::fs::create_dir_all(dir.join(sub)).map_err(|e| format!("cannot create {sub}: {e}"))?;
    }
    std::fs::write(dir.join("Caddyfile"), caddyfile(&entries))
        .map_err(|e| format!("cannot write Caddyfile: {e}"))?;
    let dns = entries.iter().any(|e| e.2);
    let env_path = dir.join("cloudflare.env");
    if dns {
        let token = crate::public::dns_token()
            .ok_or("Cloudflare is not connected: paste a token in Settings → Cloudflare first")?;
        write_private(&env_path, &format!("CLOUDFLARE_API_TOKEN={token}\n"))?;
        std::fs::write(dir.join("Dockerfile"), dockerfile())
            .map_err(|e| format!("cannot write Dockerfile: {e}"))?;
    } else {
        let _ = std::fs::remove_file(&env_path);
    }
    std::fs::write(&compose, compose_yaml(&dir, dns))
        .map_err(|e| format!("cannot write compose.yaml: {e}"))?;
    let compose_path = compose.display().to_string();
    let was_running = running(data_dir).await;
    let mut up = vec!["compose", "-f", &compose_path, "up", "-d"];
    if dns {
        up.push("--build");
    }
    docker(data_dir, &up).await?;
    if was_running {
        docker(
            data_dir,
            &[
                "exec",
                CONTAINER,
                "caddy",
                "reload",
                "--config",
                "/etc/caddy/Caddyfile",
                "--address",
                ADMIN_SOCK,
            ],
        )
        .await
        .map_err(|e| format!("Caddy reload failed: {e}"))?;
    }
    Ok(())
}

fn write_private(path: &Path, content: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    f.write_all(content.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

pub async fn running(data_dir: &Path) -> bool {
    docker(
        data_dir,
        &["inspect", "-f", "{{.State.Running}}", CONTAINER],
    )
    .await
    .is_ok_and(|s| s.trim() == "true")
}

/// One preflight line: (ok, blocks the publish when not ok, text).
pub type Check = (bool, bool, String);

/// Listener lines of `ss -ltnH` that use `port`.
fn port_busy(ss: &str, port: u16) -> bool {
    let suffix = format!(":{port}");
    ss.lines().any(|l| {
        l.split_whitespace()
            .nth(3)
            .is_some_and(|a| a.ends_with(&suffix))
    })
}

/// What a direct publish is about to do, for the checks.
pub struct Target<'a> {
    pub host: &'a str,
    pub port: Option<u16>,
    /// The address the DNS record points (or will point) at.
    pub ip: std::net::Ipv4Addr,
    /// Certificate through a DNS challenge instead of port 80.
    pub dns_challenge: bool,
    /// Dockwren writes the DNS record itself.
    pub writes_dns: bool,
}

/// Things that must hold for Let's Encrypt to succeed. Read-only.
pub async fn preflight(data_dir: &Path, t: &Target<'_>, view: &crate::dnslook::View) -> Vec<Check> {
    let (host, dns) = (t.host, t.dns_challenge);
    let mut v: Vec<Check> = Vec::new();
    v.push(match t.port {
        Some(p) => (true, false, format!("App listens on 127.0.0.1:{p}.")),
        None => (
            false,
            true,
            "This app has no web port to publish.".to_string(),
        ),
    });
    let ours = running(data_dir).await;
    let ss = Command::new("ss")
        .arg("-ltnH")
        .output()
        .await
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    for p in if dns { vec![443u16] } else { vec![80u16, 443] } {
        v.push(if port_busy(&ss, p) && !ours {
            (
                false,
                true,
                format!(
                    "Port {p} is already used by another program on this server. Free it first."
                ),
            )
        } else {
            (true, false, format!("Port {p} is free for Caddy."))
        });
    }
    if !t.writes_dns {
        let found: Vec<String> = view.a.iter().map(ToString::to_string).collect();
        v.push(if view.a.is_empty() {
            (false, true, format!("{host} has no DNS record yet. Add the record shown below, then publish."))
        } else if view.a.contains(&t.ip) {
            (true, false, format!("{host} points at this server ({}).", t.ip))
        } else {
            (
                false,
                false,
                format!(
                    "{host} points at {}, but this server's address is {}. If it is a proxy address (Cloudflare's orange cloud), switch the record to DNS only; otherwise fix the record.",
                    found.join(", "),
                    t.ip
                ),
            )
        });
        if !view.aaaa.is_empty() {
            v.push((false, false, format!("{host} also has an IPv6 (AAAA) record. Let's Encrypt tries it first: remove it unless it reaches this server.")));
        }
    }
    if dns {
        v.push(match crate::public::dns_token() {
            Some(_) => (true, false, "The certificate is requested with a DNS challenge, so port 80 is not needed.".to_string()),
            None => (false, true, "No Cloudflare token: paste one in Settings → Cloudflare (it needs Zone / DNS / Edit and Zone / Zone / Read).".to_string()),
        });
    }
    let ufw = !dns
        && Command::new("systemctl")
            .args(["is-active", "ufw"])
            .output()
            .await
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "active")
            .unwrap_or(false);
    if ufw {
        v.push((
            false,
            false,
            "The ufw firewall is active here, and Let's Encrypt cannot reach this server unless 80 and 443 are open. Dockwren does not change your firewall; run on the server: sudo ufw allow 80/tcp && sudo ufw allow 443/tcp".to_string(),
        ));
    }
    v.push((
        true,
        false,
        if dns {
            "To open the app from the internet, port 443 must be forwarded to this server (and allowed in ufw if it is active); for your own network or Tailscale only, nothing needs forwarding.".to_string()
        } else {
            "Ports 80 and 443 must also be forwarded to this server on your router or firewall."
                .to_string()
        },
    ));
    v
}

/// Stop publishing an app directly: Caddy drops the name (and goes away with the last one).
pub async fn turn_off(data_dir: &Path, instances_root: &Path, dir: &Path) -> Result<(), String> {
    set_direct(dir, false)?;
    reconcile(data_dir, instances_root).await
}

/// `notAfter=Feb 15 13:35:21 2027 GMT` (openssl output) -> `Feb 15 2027`.
fn parse_not_after(out: &str) -> Option<String> {
    let rest = out
        .lines()
        .find_map(|l| l.trim().strip_prefix("notAfter="))?;
    let p: Vec<&str> = rest.split_whitespace().collect();
    (p.len() >= 4).then(|| format!("{} {} {}", p[0], p[1], p[3]))
}

/// Expiry date of the certificate Caddy serves for `host` (asked over TLS on this machine).
/// None when openssl is missing or no certificate is served yet.
pub async fn cert_expiry(host: &str) -> Option<String> {
    let script = format!(
        "echo | openssl s_client -connect 127.0.0.1:443 -servername {host} 2>/dev/null | openssl x509 -noout -enddate"
    );
    let out = tokio::time::timeout(
        Duration::from_secs(6),
        Command::new("sh").args(["-c", &script]).output(),
    )
    .await
    .ok()?
    .ok()?;
    parse_not_after(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caddyfile_has_one_block_per_host() {
        let f = caddyfile(&[
            ("a.example.com".into(), 8081, false),
            ("b.example.com".into(), 8082, false),
        ]);
        assert!(f.contains("a.example.com {\n\treverse_proxy 127.0.0.1:8081\n}"));
        assert!(f.contains("b.example.com {\n\treverse_proxy 127.0.0.1:8082\n}"));
        assert!(f.starts_with("{\n\tadmin unix//config/admin.sock\n}"));
    }

    #[test]
    fn dns_host_gets_a_tls_block_with_the_token_from_the_environment() {
        let f = caddyfile(&[("c.example.com".into(), 8083, true)]);
        assert!(f.contains("tls {\n\t\tdns cloudflare {env.CLOUDFLARE_API_TOKEN}\n\t\tresolvers 1.1.1.1 1.0.0.1\n\t}"));
        assert!(!f.contains("token="));
        assert!(compose_yaml(Path::new("/x"), true).contains("env_file: /x/cloudflare.env"));
        assert!(!compose_yaml(Path::new("/x"), false).contains("env_file"));
        assert!(dockerfile().contains("caddy-dns/cloudflare@"));
    }

    #[test]
    fn port_detection_matches_only_listeners() {
        let ss = "LISTEN 0 4096 0.0.0.0:80 0.0.0.0:*\nLISTEN 0 4096 127.0.0.1:8080 0.0.0.0:*\nLISTEN 0 4096 [::]:443 [::]:*\n";
        assert!(port_busy(ss, 80));
        assert!(port_busy(ss, 443));
        assert!(!port_busy(ss, 8));
        assert!(!port_busy("LISTEN 0 4096 127.0.0.1:8080 0.0.0.0:*", 80));
    }

    #[tokio::test]
    async fn no_copy_of_the_token_stays_when_nothing_is_published() {
        let data = std::env::temp_dir().join(format!("dockwren-direct-{}", std::process::id()));
        let instances = data.join("instances");
        std::fs::create_dir_all(caddy_dir(&data)).unwrap();
        std::fs::create_dir_all(&instances).unwrap();
        let env = caddy_dir(&data).join("cloudflare.env");
        std::fs::write(&env, "CLOUDFLARE_API_TOKEN=x\n").unwrap();
        // No compose file, so Docker is not asked anything.
        let result = reconcile(&data, &instances).await;
        let left = env.exists();
        std::fs::remove_dir_all(&data).unwrap();
        assert_eq!(result, Ok(()));
        assert!(!left);
    }

    #[test]
    fn expiry_is_read_from_openssl_output() {
        assert_eq!(
            parse_not_after("notAfter=Feb 15 13:35:21 2027 GMT\n").as_deref(),
            Some("Feb 15 2027")
        );
        assert_eq!(parse_not_after("garbage"), None);
    }

    #[test]
    fn mode_file_roundtrip() {
        let d = std::env::temp_dir().join(format!("dw-direct-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!is_direct(&d));
        set_direct(&d, true).unwrap();
        assert!(is_direct(&d) && !is_dns(&d));
        set_mode(&d, true, true).unwrap();
        assert!(is_direct(&d) && is_dns(&d));
        set_direct(&d, false).unwrap();
        assert!(!is_direct(&d));
        set_direct(&d, false).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}
