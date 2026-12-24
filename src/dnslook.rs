//! Looks names up at the domain's own name servers, so a record that was just added is seen at
//! once (an ordinary resolver keeps "no such name" for a long time). Only what publishing needs:
//! NS, A and AAAA, over UDP. `DOCKWREN_DNS=ip:port` replaces every server asked.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::net::UdpSocket;

const A: u16 = 1;
const NS: u16 = 2;
const AAAA: u16 = 28;

/// Used only to find which name servers a domain has.
const RESOLVERS: [&str; 2] = ["1.1.1.1:53", "8.8.8.8:53"];
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Data {
    A(Ipv4Addr),
    Aaaa(Ipv6Addr),
    Ns(String),
}

#[derive(Debug, Default)]
pub struct Reply {
    pub id: u16,
    pub rcode: u8,
    pub answers: Vec<Data>,
}

/// What the outside world is told about a host name.
#[derive(Debug, Default, Clone)]
pub struct View {
    /// The domain that has name servers (`example.com` for `blog.example.com`).
    pub zone: Option<String>,
    pub nameservers: Vec<String>,
    pub a: Vec<Ipv4Addr>,
    pub aaaa: Vec<Ipv6Addr>,
}

fn encode(id: u16, name: &str, qtype: u16, recurse: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(name.len() + 18);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[u8::from(recurse), 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.') {
        let len = u8::try_from(label.len())
            .ok()
            .filter(|l| (1..=63).contains(l))?;
        out.push(len);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    Some(out)
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]))
}

/// The name starting at `pos` and the position right after it. Compression pointers are
/// followed a limited number of times, so a loop in a hostile answer ends.
fn read_name(b: &[u8], mut pos: usize) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut after = None;
    for _ in 0..128 {
        let len = *b.get(pos)?;
        match len & 0xC0 {
            0xC0 => {
                after.get_or_insert(pos + 2);
                pos = usize::from(u16_at(b, pos)? & 0x3FFF);
            }
            0 if len == 0 => return Some((name, after.unwrap_or(pos + 1))),
            0 => {
                let label = b.get(pos + 1..pos + 1 + usize::from(len))?;
                if !name.is_empty() {
                    name.push('.');
                }
                name.extend(label.iter().map(|c| char::from(c.to_ascii_lowercase())));
                if name.len() > 255 {
                    return None;
                }
                pos += 1 + usize::from(len);
            }
            _ => return None,
        }
    }
    None
}

fn parse(b: &[u8]) -> Option<Reply> {
    let id = u16_at(b, 0)?;
    let flags = u16_at(b, 2)?;
    if flags & 0x8000 == 0 {
        return None;
    }
    let (questions, answers) = (u16_at(b, 4)?, u16_at(b, 6)?);
    let mut pos = 12;
    for _ in 0..questions {
        pos = read_name(b, pos)?.1 + 4;
    }
    let mut out = Reply {
        id,
        rcode: (flags & 0x000F) as u8,
        answers: Vec::new(),
    };
    for _ in 0..answers {
        // A truncated reply keeps what was read in full.
        let Some((_, p)) = read_name(b, pos) else {
            break;
        };
        let (Some(kind), Some(len)) = (u16_at(b, p), u16_at(b, p + 8)) else {
            break;
        };
        let data_at = p + 10;
        let Some(data) = b.get(data_at..data_at + usize::from(len)) else {
            break;
        };
        match kind {
            A => {
                if let Ok(x) = <[u8; 4]>::try_from(data) {
                    out.answers.push(Data::A(Ipv4Addr::from(x)));
                }
            }
            AAAA => {
                if let Ok(x) = <[u8; 16]>::try_from(data) {
                    out.answers.push(Data::Aaaa(Ipv6Addr::from(x)));
                }
            }
            NS => {
                if let Some((n, _)) = read_name(b, data_at) {
                    out.answers.push(Data::Ns(n));
                }
            }
            _ => {}
        }
        pos = data_at + usize::from(len);
    }
    Some(out)
}

async fn ask(server: SocketAddr, name: &str, qtype: u16, recurse: bool) -> Option<Reply> {
    let id = rand::random::<u16>();
    let query = encode(id, name, qtype, recurse)?;
    let bind: SocketAddr = match server.ip() {
        IpAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        IpAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    let socket = UdpSocket::bind(bind).await.ok()?;
    socket.connect(server).await.ok()?;
    socket.send(&query).await.ok()?;
    let mut buf = [0u8; 4096];
    let n = tokio::time::timeout(TIMEOUT, socket.recv(&mut buf))
        .await
        .ok()?
        .ok()?;
    parse(&buf[..n]).filter(|r| r.id == id)
}

fn override_server() -> Option<SocketAddr> {
    std::env::var("DOCKWREN_DNS").ok()?.parse().ok()
}

async fn ask_resolver(name: &str, qtype: u16) -> Option<Reply> {
    if let Some(s) = override_server() {
        return ask(s, name, qtype, true).await;
    }
    for r in RESOLVERS {
        if let Some(reply) = ask(r.parse().ok()?, name, qtype, true).await {
            return Some(reply);
        }
    }
    None
}

/// `host` and its parents that could have name servers, longest first; never a bare TLD.
fn zone_candidates(host: &str) -> Vec<String> {
    let labels: Vec<&str> = host.split('.').collect();
    (0..labels.len().saturating_sub(1))
        .map(|i| labels[i..].join("."))
        .collect()
}

/// Addresses of the domain's own name servers.
async fn authorities(names: &[String]) -> Vec<SocketAddr> {
    if let Some(s) = override_server() {
        return vec![s];
    }
    let mut out = Vec::new();
    for n in names.iter().take(2) {
        if let Ok(Ok(it)) =
            tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((n.as_str(), 53))).await
        {
            out.extend(it.filter(SocketAddr::is_ipv4).take(1));
        }
    }
    out
}

/// Ask for `host`'s addresses. When the domain's servers cannot be reached (or the name is a
/// CNAME leading elsewhere) the system resolver answers instead.
pub async fn view(host: &str) -> View {
    let mut v = View::default();
    for cand in zone_candidates(host) {
        let names: Vec<String> = ask_resolver(&cand, NS)
            .await
            .map(|r| {
                r.answers
                    .into_iter()
                    .filter_map(|d| match d {
                        Data::Ns(n) => Some(n),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !names.is_empty() {
            v.zone = Some(cand);
            v.nameservers = names;
            v.nameservers.sort();
            break;
        }
    }
    let mut answered = false;
    for server in authorities(&v.nameservers).await {
        let (Some(four), Some(six)) = (
            ask(server, host, A, false).await,
            ask(server, host, AAAA, false).await,
        ) else {
            continue;
        };
        for d in four.answers.into_iter().chain(six.answers) {
            match d {
                Data::A(ip) => v.a.push(ip),
                Data::Aaaa(ip) => v.aaaa.push(ip),
                Data::Ns(_) => {}
            }
        }
        // rcode 3 is "no such name": a real answer, nothing to add.
        answered = !v.a.is_empty() || !v.aaaa.is_empty() || four.rcode == 3;
        break;
    }
    if !answered
        && override_server().is_none()
        && let Ok(Ok(it)) =
            tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((host, 443))).await
    {
        for a in it {
            match a.ip() {
                IpAddr::V4(ip) => v.a.push(ip),
                IpAddr::V6(ip) => v.aaaa.push(ip),
            }
        }
    }
    v.a.sort();
    v.a.dedup();
    v.aaaa.sort();
    v.aaaa.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// A reply to one question with `records` as (type, data), names compressed to the question.
    fn reply(id: u16, name: &str, records: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut b = encode(id, name, A, false).unwrap();
        b[2] = 0x84;
        b[7] = records.len() as u8;
        for (kind, data) in records {
            b.extend_from_slice(&[0xC0, 12]);
            b.extend_from_slice(&kind.to_be_bytes());
            b.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
            b.extend_from_slice(&(data.len() as u16).to_be_bytes());
            b.extend_from_slice(data);
        }
        b
    }

    #[test]
    fn reads_addresses_and_name_servers() {
        let ip = Ipv4Addr::from([203, 0, 113, 7]);
        // `ns1` + pointer back to the question name.
        let ns = vec![3, b'N', b's', b'1', 0xC0, 12];
        let r = parse(&reply(
            7,
            "example.com",
            &[(A, ip.octets().to_vec()), (NS, ns), (16, vec![1, b'x'])],
        ))
        .unwrap();
        assert_eq!(r.id, 7);
        assert_eq!(r.answers, [Data::A(ip), Data::Ns("ns1.example.com".into())]);
    }

    #[test]
    fn a_pointer_loop_and_a_query_are_refused() {
        let mut b = encode(1, "a.example", A, false).unwrap();
        b[2] = 0x80;
        b[5] = 1;
        b[12] = 0xC0;
        b[13] = 12;
        assert!(parse(&b).is_none());
        assert!(parse(&encode(1, "a.example", A, true).unwrap()).is_none());
    }

    #[test]
    fn candidates_include_the_host_and_stop_before_the_tld() {
        assert_eq!(
            zone_candidates("blog.example.com"),
            ["blog.example.com", "example.com"]
        );
        assert_eq!(zone_candidates("example.com"), ["example.com"]);
    }

    #[test]
    fn a_bad_label_is_not_sent() {
        assert!(encode(1, "a..b", A, true).is_none());
        assert!(encode(1, &"a".repeat(64), A, true).is_none());
    }

    proptest! {
        #[test]
        fn parsing_never_panics(b in proptest::collection::vec(any::<u8>(), 0..600)) {
            let _ = parse(&b);
        }

        #[test]
        fn parsing_a_damaged_reply_never_panics(at in 0usize..80, byte in any::<u8>(), cut in 0usize..80) {
            let mut b = reply(1, "example.com", &[(A, vec![1, 2, 3, 4]), (NS, vec![1, b'n', 0xC0, 12])]);
            let i = at % b.len();
            b[i] = byte;
            b.truncate(b.len().saturating_sub(cut));
            let _ = parse(&b);
        }
    }
}
