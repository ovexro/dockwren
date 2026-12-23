//! Single-admin authentication: Argon2 password hash on disk, persistent sessions
//! (stored hashed), and a simple login rate limit.

use std::{
    collections::HashMap,
    fs, io,
    net::SocketAddr,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use askama::Template;
use axum::{
    Extension, Form,
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const COOKIE_NAME: &str = "dockwren_session";
const SESSION_TTL_SECS: u64 = 12 * 60 * 60;
mod limiter;
mod passkey;
mod twofa;
use limiter::{Scope, Verdict};
pub use passkey::{
    login_code, login_passkey, reauth_factors, reauth_options, register as passkey_register,
    register_options as passkey_options, remove as passkey_remove, show as passkeys_show,
};
pub use twofa::{
    disable as disable_two_factor, enable as twofa_enable, recovery_renew, recovery_show,
    show as twofa_show, start as twofa_start, turn_off as twofa_disable,
};

const HASH_FILE: &str = "admin.hash";
const SESSION_FILE: &str = "sessions";
const PASSWORD_LEN: usize = 24;
const PASSWORD_CHARS: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// The admin credential currently in force. `fp` ties sessions to it: changing the
/// password changes the fingerprint and so signs everyone out.
struct Cred {
    hash: PasswordHash,
    fp: String,
    mtime: Option<SystemTime>,
}

struct Session {
    expires: u64, // unix seconds
    fp: String,
    created: u64, // unix seconds
    from: String, // client address hint, no spaces; empty when unknown
}

/// One signed-in browser, for the Sessions panel.
pub struct SessionRow {
    pub created: String,
    pub expires: String,
    pub from: String,
    pub current: bool,
}

pub struct Auth {
    cred: Mutex<Cred>,
    hash_path: Option<PathBuf>,
    sessions_path: Option<PathBuf>,
    secure_cookie: bool,
    sessions: Mutex<HashMap<String, Session>>, // key: sha256(token) in hex
    limiter: Mutex<limiter::Limits>,
    /// Data dir: where the optional 2FA files live (`None` in tests = 2FA unavailable).
    dir: Option<PathBuf>,
    /// Last accepted TOTP step, so a code cannot be used twice.
    last_step: Mutex<u64>,
    /// Secret shown during setup, not active until confirmed with a code.
    pending: Mutex<Option<Vec<u8>>>,
    /// Passkey challenges in flight (registration, or a password-verified sign-in).
    pk_pending: Mutex<HashMap<String, passkey::Pending>>,
}

pub type SharedAuth = Arc<Auth>;

/// Generates a strong random password (no look-alike characters).
pub fn generate_password() -> String {
    (0..PASSWORD_LEN)
        .map(|_| PASSWORD_CHARS[rand::random_range(0..PASSWORD_CHARS.len())] as char)
        .collect()
}

pub fn hash_password(password: &str) -> String {
    Argon2::default()
        .hash_password(password.as_bytes())
        .expect("hashing a password")
        .to_string()
}

pub(crate) fn sha_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn ensure_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Writes `content` to `path` (mode 0600) via a temp file and rename, so readers never see a partial file.
fn write_private(path: &Path, content: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    io::Write::write_all(&mut file, content.as_bytes())?;
    file.sync_all()?;
    fs::rename(&tmp, path)
}

/// Loads the admin hash from `<data_dir>/admin.hash`. On first run, generates a
/// password, stores only its hash (mode 0600) and returns the password once.
pub fn load_or_create(data_dir: &Path) -> io::Result<(String, Option<String>)> {
    ensure_dir(data_dir)?;
    let path = data_dir.join(HASH_FILE);
    match fs::read_to_string(&path) {
        Ok(hash) => Ok((hash.trim().to_string(), None)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let password = generate_password();
            let hash = hash_password(&password);
            write_private(&path, &hash)?;
            Ok((hash, Some(password)))
        }
        Err(e) => Err(e),
    }
}

/// Replaces the admin password with a freshly generated one and returns it. A running
/// server picks the change up on its next request and signs all sessions out.
pub fn set_password(data_dir: &Path) -> io::Result<String> {
    ensure_dir(data_dir)?;
    let password = generate_password();
    write_private(&data_dir.join(HASH_FILE), &hash_password(&password))?;
    let _ = fs::remove_file(data_dir.join(SESSION_FILE));
    Ok(password)
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::fill(&mut bytes[..]);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn parse_cred(hash: &str) -> Result<(PasswordHash, String), String> {
    let hash = hash.trim();
    let parsed = hash
        .parse::<PasswordHash>()
        .map_err(|e| format!("invalid admin hash: {e}"))?;
    Ok((parsed, sha_hex(hash)))
}

impl Auth {
    /// In-memory only (no files): used by tests.
    #[cfg(test)]
    pub fn new(hash: &str, secure_cookie: bool) -> Result<Self, String> {
        let (hash, fp) = parse_cred(hash)?;
        Ok(Self {
            cred: Mutex::new(Cred {
                hash,
                fp,
                mtime: None,
            }),
            hash_path: None,
            sessions_path: None,
            secure_cookie,
            sessions: Mutex::default(),
            limiter: Mutex::default(),
            dir: None,
            last_step: Mutex::default(),
            pending: Mutex::default(),
            pk_pending: Mutex::default(),
        })
    }

    /// Data dir of a production instance (`None` in unit tests).
    pub fn data_dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Production: credential and sessions live in `data_dir`.
    pub fn open(data_dir: &Path, secure_cookie: bool) -> Result<Self, String> {
        let hash_path = data_dir.join(HASH_FILE);
        let sessions_path = data_dir.join(SESSION_FILE);
        let text =
            fs::read_to_string(&hash_path).map_err(|e| format!("cannot read admin hash: {e}"))?;
        let (hash, fp) = parse_cred(&text)?;
        let mtime = fs::metadata(&hash_path).and_then(|m| m.modified()).ok();
        let auth = Self {
            cred: Mutex::new(Cred { hash, fp, mtime }),
            hash_path: Some(hash_path),
            sessions_path: Some(sessions_path.clone()),
            secure_cookie,
            sessions: Mutex::new(load_sessions(&sessions_path)),
            limiter: Mutex::default(),
            dir: Some(data_dir.to_path_buf()),
            last_step: Mutex::default(),
            pending: Mutex::default(),
            pk_pending: Mutex::default(),
        };
        Ok(auth)
    }

    /// Current credential, re-read from disk when the file changed (e.g. `set-password`).
    fn credential(&self) -> (PasswordHash, String) {
        let mut cred = self.cred.lock().unwrap();
        if let Some(path) = &self.hash_path {
            let mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
            if mtime != cred.mtime {
                if let Ok((hash, fp)) = fs::read_to_string(path)
                    .map_err(|e| e.to_string())
                    .and_then(|t| parse_cred(&t))
                {
                    cred.hash = hash;
                    cred.fp = fp;
                }
                cred.mtime = mtime;
            }
        }
        (cred.hash.clone(), cred.fp.clone())
    }

    fn verify(&self, password: &str) -> bool {
        let (hash, _) = self.credential();
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    }

    /// Counts one sign-in or second-factor attempt BEFORE it is checked, and says whether it may go
    /// ahead (counting after the slow check would let parallel requests all pass). See `limiter`
    /// for who is counted with whom and how long a lock lasts.
    fn begin_attempt(&self, scope: &Scope) -> bool {
        let verdict = self
            .limiter
            .lock()
            .unwrap()
            .begin(scope, std::time::Instant::now());
        if verdict == Verdict::JustLocked {
            crate::signin::lockout();
        }
        verdict == Verdict::Go
    }

    /// Takes back an attempt that turned out to be a step of a sign-in that is still going (the
    /// right password, waiting for the passkey), not a failure. Only after `begin_attempt`.
    fn refund_attempt(&self, scope: &Scope) {
        self.limiter.lock().unwrap().refund(scope);
    }

    fn record_success(&self, scope: &Scope) {
        self.limiter.lock().unwrap().success(scope);
    }

    /// The scope of an attempt made from a signed-in session: counted against that session alone.
    fn session_scope(&self, headers: &header::HeaderMap) -> Scope {
        let hash = self.session_of(headers).map(sha_hex);
        Scope::session(hash.as_deref())
    }

    fn persist(&self, sessions: &HashMap<String, Session>) {
        if let Some(path) = &self.sessions_path {
            let text: String = sessions
                .iter()
                .map(|(k, s)| format!("{k} {} {} {} {}\n", s.expires, s.fp, s.created, s.from))
                .collect();
            if let Err(e) = write_private(path, &text) {
                eprintln!("warning: cannot save sessions: {e}");
            }
        }
    }

    fn create_session(&self, from: &str) -> String {
        let (_, fp) = self.credential();
        let token = random_token();
        let now = now_unix();
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, s| s.expires > now);
        sessions.insert(
            sha_hex(&token),
            Session {
                expires: now + SESSION_TTL_SECS,
                fp,
                created: now,
                from: clean_hint(from),
            },
        );
        self.persist(&sessions);
        token
    }

    fn session_valid(&self, token: &str) -> bool {
        let (_, fp) = self.credential();
        let sessions = self.sessions.lock().unwrap();
        sessions
            .get(&sha_hex(token))
            .is_some_and(|s| now_unix() < s.expires && s.fp == fp)
    }

    fn end_session(&self, token: &str) {
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.remove(&sha_hex(token)).is_some() {
            self.persist(&sessions);
        }
    }

    /// Live sessions of the current credential, newest first. `current` is this browser's token.
    pub fn session_rows(&self, current: Option<&str>) -> Vec<SessionRow> {
        let (_, fp) = self.credential();
        let now = now_unix();
        let me = current.map(sha_hex);
        let sessions = self.sessions.lock().unwrap();
        let mut list: Vec<(&String, &Session)> = sessions
            .iter()
            .filter(|(_, s)| s.expires > now && s.fp == fp)
            .collect();
        list.sort_by_key(|(_, s)| std::cmp::Reverse(s.created));
        list.into_iter()
            .map(|(k, s)| SessionRow {
                created: crate::apps::utc_stamp(s.created),
                expires: crate::apps::utc_stamp(s.expires),
                from: s.from.clone(),
                current: me.as_deref() == Some(k.as_str()),
            })
            .collect()
    }

    /// Ends every session except `keep`; returns how many were ended.
    fn end_other_sessions(&self, keep: &str) -> usize {
        let keep = sha_hex(keep);
        let mut sessions = self.sessions.lock().unwrap();
        let before = sessions.len();
        sessions.retain(|k, _| *k == keep);
        let ended = before - sessions.len();
        if ended > 0 {
            self.persist(&sessions);
        }
        ended
    }

    /// Valid session token in `headers`, if any.
    pub fn session_of<'a>(&self, headers: &'a header::HeaderMap) -> Option<&'a str> {
        session_token(headers).filter(|t| self.session_valid(t))
    }

    /// Password (and TOTP/recovery code when 2FA is on) check for sensitive actions, counted
    /// against the signed-in session that asks.
    pub async fn reauth(
        self: &Arc<Self>,
        headers: &header::HeaderMap,
        password: String,
        code: &str,
    ) -> bool {
        let scope = self.session_scope(headers);
        if !self.begin_attempt(&scope) {
            return false;
        }
        let me = Arc::clone(self);
        let ok = tokio::task::spawn_blocking(move || me.verify(&password))
            .await
            .unwrap_or(false);
        if ok && self.second_factor(headers, code) {
            self.record_success(&scope);
            true
        } else {
            false
        }
    }

    fn cookie(&self, value: &str, max_age: u64) -> HeaderValue {
        let secure = if self.secure_cookie { "; Secure" } else { "" };
        HeaderValue::from_str(&format!(
            "{COOKIE_NAME}={value}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}{secure}"
        ))
        .expect("valid cookie header")
    }
}

fn load_sessions(path: &Path) -> HashMap<String, Session> {
    let now = now_unix();
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            let key = parts.next()?.to_string();
            let expires: u64 = parts.next()?.parse().ok()?;
            let fp = parts.next()?.to_string();
            // Older files have no creation time or address: assume a full-length session.
            let created: u64 = parts
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(|| expires.saturating_sub(SESSION_TTL_SECS));
            let from = parts.next().unwrap_or("").to_string();
            (expires > now && key.len() == 64).then_some((
                key,
                Session {
                    expires,
                    fp,
                    created,
                    from,
                },
            ))
        })
        .collect()
}

pub(crate) fn session_token(req_headers: &header::HeaderMap) -> Option<&str> {
    req_headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE_NAME)
        .map(|(_, value)| value)
}

/// Middleware: everything behind it needs a valid session.
pub async fn require_session(State(auth): State<SharedAuth>, req: Request, next: Next) -> Response {
    match session_token(req.headers()) {
        Some(t) if auth.session_valid(t) => next.run(req).await,
        _ => Redirect::to("/login").into_response(),
    }
}

#[derive(Template)]
#[template(path = "login.html")]
struct LoginTemplate {
    error: Option<&'static str>,
    assets: String,
}

fn login_page(status: StatusCode, error: Option<&'static str>) -> Response {
    let body = LoginTemplate {
        error,
        assets: crate::asset_version(),
    }
    .render()
    .expect("login template renders");
    (status, Html(body)).into_response()
}

pub async fn login_form() -> Response {
    login_page(StatusCode::OK, None)
}

#[derive(Deserialize)]
pub struct LoginForm {
    password: String,
    /// Authenticator or recovery code; only needed when 2FA is on.
    #[serde(default)]
    code: String,
}

/// Is a connection from this peer one a proxy of ours could make (Caddy or `cloudflared` on this
/// machine or its Docker network)? Only then is `X-Forwarded-For` believed: a client that reaches
/// the panel directly could write anything in it, for instance an address already known, so that a
/// sign-in from somewhere new raises no alert.
fn proxy_peer(ip: std::net::IpAddr) -> bool {
    match ip.to_canonical() {
        std::net::IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        std::net::IpAddr::V6(a) => a.is_loopback() || a.is_unique_local(),
    }
}

/// What the proxy says the client's address is, when the peer may be a proxy: the last entry of
/// `X-Forwarded-For`, the one the proxy wrote itself. Everything before it, and `Cf-Connecting-Ip`,
/// can be what the client sent: only Cloudflare overwrites that header, and Cloudflare also puts the
/// address it saw at the end of `X-Forwarded-For`.
fn proxy_claim<'a>(
    info: &Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &'a header::HeaderMap,
) -> Option<&'a str> {
    let peer = info.as_ref()?.0.0.ip();
    if !proxy_peer(peer) {
        return None;
    }
    let line = headers.get_all("x-forwarded-for").iter().next_back()?;
    let last = line.to_str().ok()?.rsplit(',').next()?.trim();
    (!last.is_empty()).then_some(last)
}

/// The peer address, plus the proxy's claim about the client when the peer is a proxy of ours.
fn source(info: Option<Extension<ConnectInfo<SocketAddr>>>, headers: &header::HeaderMap) -> String {
    let peer = info
        .as_ref()
        .map_or_else(|| "unknown".to_string(), |c| c.0.0.ip().to_string());
    match proxy_claim(&info, headers) {
        Some(f) => format!(
            "from {peer} (proxy says {})",
            f.chars().take(60).collect::<String>()
        ),
        None => format!("from {peer}"),
    }
}

/// The scope of a sign-in attempt: the client's address, as `source` describes it, which is
/// "known" when a sign-in from it has succeeded before.
fn login_scope(src: &str) -> Scope {
    let addr = crate::signin::address_of(src);
    let first = addr.as_deref().map(limiter::first_entry);
    Scope::address(first, first.is_some_and(crate::signin::is_known))
}

/// Short address hint stored with a session: the proxy's client address when the peer is a proxy
/// of ours, otherwise the peer address.
fn client_hint(
    info: &Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &header::HeaderMap,
) -> String {
    proxy_claim(info, headers)
        .map(String::from)
        .or_else(|| info.as_ref().map(|c| c.0.0.ip().to_string()))
        .unwrap_or_default()
}

/// Keeps only characters of an IP address, so the value is safe in the one-line session file.
fn clean_hint(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_hexdigit() || matches!(c, '.' | ':'))
        .take(45)
        .collect()
}

pub async fn login_submit(
    State(auth): State<SharedAuth>,
    info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: header::HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    let hint = client_hint(&info, &headers);
    let src = source(info, &headers);
    let scope = login_scope(&src);
    if !auth.begin_attempt(&scope) {
        crate::audit::record("login.locked", &src);
        return login_page(
            StatusCode::TOO_MANY_REQUESTS,
            Some("Too many attempts. Try again later."),
        );
    }
    // Argon2 is CPU-heavy: keep it off the async workers.
    let checker = Arc::clone(&auth);
    let code = form.code.clone();
    let ok = tokio::task::spawn_blocking(move || checker.verify(&form.password))
        .await
        .unwrap_or(false);
    // A registered passkey stands in for the typed code: password right, no code given.
    // This step does tell a right password from a wrong one. Accepted: showing it to everyone would
    // reveal the passkeys and weaken the attempt limit. The audit log records it instead.
    if ok
        && code.trim().is_empty()
        && let Some((rp, _)) = passkey::host_of(&headers)
        && !auth.passkeys_for(&rp).is_empty()
    {
        crate::audit::record(
            "login.password",
            &format!("{src} (right password, passkey not confirmed yet)"),
        );
        let (pending, _) = auth.login_challenge(&rp);
        auth.refund_attempt(&scope);
        return passkey::passkey_login_page(&auth, &pending, None);
    }
    // One message for a wrong password and a wrong code, so it does not say which one it was.
    if !ok || !auth.second_factor_ok(&code) {
        crate::audit::record("login.failed", &src);
        return login_page(StatusCode::UNAUTHORIZED, Some("Wrong password or code."));
    }
    auth.record_success(&scope);
    crate::audit::record("login", &src);
    crate::signin::success(&src);
    let token = auth.create_session(&hint);
    let mut res = Redirect::to("/").into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, auth.cookie(&token, SESSION_TTL_SECS));
    res
}

pub async fn logout(State(auth): State<SharedAuth>, headers: header::HeaderMap) -> Response {
    if let Some(t) = session_token(&headers) {
        auth.end_session(t);
        crate::audit::record("logout", "");
    }
    let mut res = Redirect::to("/login").into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, auth.cookie("", 0));
    res
}

#[derive(Template)]
#[template(path = "sessions.html")]
struct SessionsTemplate {
    rows: Vec<SessionRow>,
    ended: Option<usize>,
}

fn render_sessions(auth: &Auth, headers: &header::HeaderMap, ended: Option<usize>) -> Html<String> {
    let rows = auth.session_rows(session_token(headers));
    Html(
        SessionsTemplate { rows, ended }
            .render()
            .expect("sessions template renders"),
    )
}

pub async fn sessions_show(
    State(auth): State<SharedAuth>,
    headers: header::HeaderMap,
) -> Html<String> {
    render_sessions(&auth, &headers, None)
}

/// "Sign out everywhere else": ends every session but this browser's.
pub async fn sessions_end_others(
    State(auth): State<SharedAuth>,
    headers: header::HeaderMap,
) -> Html<String> {
    let ended = session_token(&headers).map(|t| auth.end_other_sessions(t));
    if let Some(n) = ended {
        crate::audit::record("sessions.end_others", &format!("{n} ended"));
    }
    render_sessions(&auth, &headers, ended)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("dockwren-auth-{}", generate_password()))
    }

    #[test]
    fn a_proxy_header_is_believed_only_from_a_proxy_peer() {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
        let conn = |ip: IpAddr| Some(Extension(ConnectInfo(SocketAddr::new(ip, 4000))));
        let v4 = |o: [u8; 4]| IpAddr::V4(Ipv4Addr::from(o));
        let v6 = |s: [u16; 8]| IpAddr::V6(Ipv6Addr::from(s));
        let mut h = header::HeaderMap::new();
        // What a client can forge comes first; the proxy's own entry is the last one.
        h.insert("cf-connecting-ip", "203.0.113.66".parse().unwrap());
        h.append("x-forwarded-for", "203.0.113.66".parse().unwrap());
        h.append(
            "x-forwarded-for",
            "203.0.113.67, 203.0.113.7".parse().unwrap(),
        );
        let proxies = [
            v4([127, 0, 0, 1]),
            v4([172, 18, 0, 4]),
            v4([10, 0, 0, 2]),
            v4([192, 168, 1, 5]),
            v6([0, 0, 0, 0, 0, 0, 0, 1]),
            v6([0xfd00, 0, 0, 0, 0, 0, 0, 2]),
            // an IPv4 peer that arrives as an IPv4-mapped IPv6 address
            v6([0, 0, 0, 0, 0, 0xffff, 0xac12, 4]),
        ];
        for proxy in proxies {
            assert_eq!(
                source(conn(proxy), &h),
                format!("from {proxy} (proxy says 203.0.113.7)")
            );
            assert_eq!(client_hint(&conn(proxy), &h), "203.0.113.7");
        }
        // Public addresses, and the shared range Tailscale uses, are clients, not proxies.
        let direct = [
            v4([198, 51, 100, 9]),
            v4([100, 64, 0, 3]),
            v6([0x2001, 0xdb8, 0, 0, 0, 0, 0, 1]),
        ];
        for d in direct {
            assert_eq!(source(conn(d), &h), format!("from {d}"));
            assert_eq!(client_hint(&conn(d), &h), d.to_string());
        }
        // No peer address at all: the claim cannot be checked, so it is not used.
        assert_eq!(source(None, &h), "from unknown");
        // A proxy that sets no X-Forwarded-For says nothing: `Cf-Connecting-Ip` is not enough.
        h.remove("x-forwarded-for");
        let local = v4([127, 0, 0, 1]);
        assert_eq!(source(conn(local), &h), "from 127.0.0.1");
        assert_eq!(client_hint(&conn(local), &h), "127.0.0.1");
    }

    #[test]
    fn sessions_survive_a_restart_and_are_stored_hashed() {
        let dir = temp_dir();
        let (_, _) = load_or_create(&dir).unwrap();
        let first = Auth::open(&dir, false).unwrap();
        let token = first.create_session("");
        assert!(first.session_valid(&token));

        let stored = fs::read_to_string(dir.join(SESSION_FILE)).unwrap();
        assert!(!stored.contains(&token), "raw token must not be on disk");

        let second = Auth::open(&dir, false).unwrap(); // "restart"
        assert!(second.session_valid(&token));
        second.end_session(&token);
        assert!(!Auth::open(&dir, false).unwrap().session_valid(&token));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn end_other_sessions_keeps_only_this_browser() {
        let dir = temp_dir();
        let (_, _) = load_or_create(&dir).unwrap();
        let auth = Auth::open(&dir, false).unwrap();
        let mine = auth.create_session("198.51.100.5");
        let other = auth.create_session("203.0.113.9");
        let rows = auth.session_rows(Some(&mine));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.iter().filter(|r| r.current).count(), 1);
        assert!(rows.iter().any(|r| r.from == "203.0.113.9" && !r.current));

        assert_eq!(auth.end_other_sessions(&mine), 1);
        assert!(auth.session_valid(&mine));
        assert!(!auth.session_valid(&other));
        // persisted: a restart sees the same
        let again = Auth::open(&dir, false).unwrap();
        assert!(again.session_valid(&mine) && !again.session_valid(&other));
        assert_eq!(again.end_other_sessions(&mine), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_session_files_without_created_or_address_still_load() {
        let dir = temp_dir();
        let (_, _) = load_or_create(&dir).unwrap();
        let auth = Auth::open(&dir, false).unwrap();
        let token = auth.create_session("");
        let (_, fp) = auth.credential();
        let expires = now_unix() + 600;
        let old = format!("{} {expires} {fp}\n", sha_hex(&token));
        fs::write(dir.join(SESSION_FILE), old).unwrap();
        let again = Auth::open(&dir, false).unwrap();
        assert!(again.session_valid(&token));
        let rows = again.session_rows(Some(&token));
        assert_eq!(rows.len(), 1);
        assert!(rows[0].current && rows[0].from.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn client_hint_keeps_only_address_characters() {
        assert_eq!(clean_hint("203.0.113.9"), "203.0.113.9");
        assert_eq!(clean_hint("2001:db8::1"), "2001:db8::1");
        // spaces or newlines would break the one-line session file
        assert_eq!(clean_hint("1.2.3.4 evil\nline"), "1.2.3.4ee");
        assert!(clean_hint(&"1".repeat(200)).len() <= 45);
    }

    #[test]
    fn set_password_applies_live_and_signs_everyone_out() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir();
        let (_, old_pw) = load_or_create(&dir).unwrap();
        let old_pw = old_pw.unwrap();
        let auth = Auth::open(&dir, false).unwrap();
        let token = auth.create_session("");
        assert!(auth.verify(&old_pw));

        // make sure the mtime differs even on coarse clocks
        std::thread::sleep(std::time::Duration::from_millis(20));
        let new_pw = set_password(&dir).unwrap();
        assert_ne!(new_pw, old_pw);
        let mode = fs::metadata(dir.join(HASH_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        assert!(auth.verify(&new_pw), "new password works without a restart");
        assert!(!auth.verify(&old_pw), "old password is rejected");
        assert!(!auth.session_valid(&token), "old sessions are signed out");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn corrupt_session_lines_are_ignored() {
        let dir = temp_dir();
        ensure_dir(&dir).unwrap();
        let far = now_unix() + 1000;
        let good = format!("{} {far} fp", "a".repeat(64));
        fs::write(
            dir.join(SESSION_FILE),
            format!("garbage\nshort 1 x\n{good}\n{} 1 old\n", "b".repeat(64)),
        )
        .unwrap();
        let loaded = load_sessions(&dir.join(SESSION_FILE));
        assert_eq!(loaded.len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    fn auth_with_2fa() -> (SharedAuth, Vec<u8>, Vec<String>, PathBuf) {
        let dir = temp_dir();
        load_or_create(&dir).unwrap();
        let auth = Auth::open(&dir, false).unwrap();
        assert!(!auth.two_factor_enabled());
        let secret = crate::totp::new_secret();
        let codes = auth.turn_on(&secret).unwrap();
        (Arc::new(auth), secret, codes, dir)
    }

    #[test]
    fn second_factor_accepts_a_fresh_code_once_and_refuses_junk() {
        let (auth, secret, _, dir) = auth_with_2fa();
        assert!(auth.two_factor_enabled());
        let code = crate::totp::code_at(&secret, now_unix());
        assert!(!auth.second_factor_ok(""));
        assert!(!auth.second_factor_ok("000000") || code == "000000");
        assert!(auth.second_factor_ok(&code));
        assert!(!auth.second_factor_ok(&code), "same code twice");
        let _ = fs::remove_dir_all(dir);
    }

    /// Turning 2FA off asks for a code so a stolen session alone cannot do it; that guess must
    /// share the sign-in lockout, or a 6-digit code can simply be tried until it fits.
    #[tokio::test]
    async fn turning_two_factor_off_obeys_the_lockout() {
        let (auth, secret, _, dir) = auth_with_2fa();
        let off = |code: String| {
            let a = Arc::clone(&auth);
            async move {
                twofa::turn_off(
                    State(a),
                    header::HeaderMap::new(),
                    Form(twofa::CodeForm::new(code)),
                )
                .await
            }
        };
        for _ in 0..limiter::MAX_FAILURES {
            let _ = off("abcdef".into()).await;
        }
        // A right code right after the lockout began must not count.
        let _ = off(crate::totp::code_at(&secret, now_unix())).await;
        assert!(auth.totp_enabled(), "a locked-out guess switched 2FA off");
        let _ = fs::remove_dir_all(dir);
    }

    /// Many requests sent at once must not all get past the lockout before the first failure is
    /// counted: the attempt is counted before the slow password check, not after it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn parallel_wrong_passwords_are_cut_off_at_the_limit() {
        let dir = temp_dir();
        load_or_create(&dir).unwrap();
        let auth = Arc::new(Auth::open(&dir, false).unwrap());
        let mut tasks = Vec::new();
        for _ in 0..40 {
            let a = Arc::clone(&auth);
            tasks.push(tokio::spawn(async move {
                let form = LoginForm {
                    password: "not the password".into(),
                    code: String::new(),
                };
                login_submit(State(a), None, header::HeaderMap::new(), Form(form))
                    .await
                    .status()
            }));
        }
        let mut checked = 0;
        for t in tasks {
            if t.await.unwrap() == StatusCode::UNAUTHORIZED {
                checked += 1;
            }
        }
        assert_eq!(
            checked,
            limiter::MAX_FAILURES as usize,
            "only the first {} guesses may be checked",
            limiter::MAX_FAILURES
        );
        let _ = fs::remove_dir_all(dir);
    }

    fn cookie_of(token: &str) -> header::HeaderMap {
        let mut h = header::HeaderMap::new();
        h.insert(
            header::COOKIE,
            format!("{COOKIE_NAME}={token}").parse().unwrap(),
        );
        h
    }

    /// Wrong guesses made from one signed-in session lock that session only: another session can
    /// still re-enter the password, and a sign-in is not slowed down.
    #[tokio::test]
    async fn a_stolen_session_locks_only_itself() {
        let dir = temp_dir();
        let (_, pw) = load_or_create(&dir).unwrap();
        let pw = pw.unwrap();
        let auth = Arc::new(Auth::open(&dir, false).unwrap());
        let stolen = cookie_of(&auth.create_session(""));
        let mine = cookie_of(&auth.create_session(""));
        for _ in 0..limiter::MAX_FAILURES {
            assert!(!auth.reauth(&stolen, "wrong".into(), "").await);
        }
        assert!(
            !auth.reauth(&stolen, pw.clone(), "").await,
            "the right password is refused while that session is locked"
        );
        assert!(auth.reauth(&mine, pw.clone(), "").await);
        let form = LoginForm {
            password: pw,
            code: String::new(),
        };
        let res = login_submit(
            State(Arc::clone(&auth)),
            None,
            header::HeaderMap::new(),
            Form(form),
        )
        .await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "sign-in still works");
        let _ = fs::remove_dir_all(dir);
    }

    /// Regression (24a2e5a): `register` handed back an attempt it had never counted when the
    /// request came by an IP address, so a session guessing the 2FA code could alternate guesses
    /// with such requests and never reach the limit.
    #[tokio::test]
    async fn a_passkey_request_by_ip_address_gives_no_attempt_back() {
        let (auth, secret, _, dir) = auth_with_2fa();
        let token = auth.create_session("");
        let mut headers = cookie_of(&token);
        let off = |code: String| {
            let a = Arc::clone(&auth);
            let h = cookie_of(&token);
            async move { twofa::turn_off(State(a), h, Form(twofa::CodeForm::new(code))).await }
        };
        for _ in 0..limiter::MAX_FAILURES {
            let _ = off("abcdef".into()).await;
        }
        headers.insert(header::HOST, "203.0.113.5:8080".parse().unwrap());
        let reg = passkey::Registration::empty_for_test();
        let _ = passkey::register(State(Arc::clone(&auth)), headers, axum::Json(reg)).await;
        // Still locked: the right code must not switch 2FA off.
        let _ = off(crate::totp::code_at(&secret, now_unix())).await;
        assert!(
            auth.totp_enabled(),
            "a request by IP address freed an attempt"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn recovery_codes_work_once_and_are_stored_hashed() {
        let (auth, _, codes, dir) = auth_with_2fa();
        assert_eq!(codes.len(), 8);
        let file = fs::read_to_string(dir.join("totp.recovery")).unwrap();
        assert!(!file.contains(&codes[0]));
        assert!(auth.second_factor_ok(&codes[0].to_uppercase()));
        assert!(!auth.second_factor_ok(&codes[0]));
        assert!(auth.second_factor_ok(&codes[1]));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn passkey_only_login_shows_the_passkey_step_and_recovery_codes_still_work() {
        let dir = temp_dir();
        load_or_create(&dir).unwrap();
        let pw = set_password(&dir).unwrap();
        let auth = Arc::new(Auth::open(&dir, false).unwrap());
        write_private(
            &dir.join("passkeys.json"),
            r#"[{"id":"aWQ","key":"AA","rp":"panel.example.test","count":0,"name":"t"}]"#,
        )
        .unwrap();
        // Passkeys alone make 2FA "on"; the typed fallback is a recovery code only.
        assert!(auth.two_factor_enabled() && !auth.totp_enabled());
        assert!(!auth.second_factor_ok("") && !auth.second_factor_ok("123456"));
        let codes = auth.ensure_recovery().unwrap();
        assert_eq!(codes.len(), 8);
        assert!(auth.ensure_recovery().unwrap().is_empty());
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let login = |host: &'static str, code: String| {
            let (a, pw) = (Arc::clone(&auth), pw.clone());
            async move {
                let mut h = header::HeaderMap::new();
                h.insert(header::HOST, host.parse().unwrap());
                login_submit(State(a), None, h, Form(LoginForm { password: pw, code })).await
            }
        };
        rt.block_on(async {
            // On the registered host the password leads to the passkey page, with no session yet.
            let res = login("panel.example.test", String::new()).await;
            assert_eq!(res.status(), StatusCode::OK);
            assert!(res.headers().get(header::SET_COOKIE).is_none());
            // Elsewhere there is no passkey for it: a recovery code is needed.
            let res = login("other.example.test", String::new()).await;
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
            let res = login("other.example.test", codes[0].clone()).await;
            assert_eq!(res.status(), StatusCode::SEE_OTHER);
            let res = login("other.example.test", codes[0].clone()).await;
            assert_eq!(
                res.status(),
                StatusCode::UNAUTHORIZED,
                "recovery code works once"
            );
        });
        assert!(twofa::disable(&dir).unwrap());
        assert!(!auth.two_factor_enabled());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn login_needs_the_code_when_on_and_cli_turns_it_off() {
        let (auth, secret, _, dir) = auth_with_2fa();
        // The test password is the one in admin.hash, which we do not know: replace it.
        let pw = set_password(&dir).unwrap();
        let login = |code: String| {
            let a = Arc::clone(&auth);
            let pw = pw.clone();
            async move {
                login_submit(
                    State(a),
                    None,
                    header::HeaderMap::new(),
                    Form(LoginForm { password: pw, code }),
                )
                .await
                .status()
            }
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            assert_eq!(login(String::new()).await, StatusCode::UNAUTHORIZED);
            let code = crate::totp::code_at(&secret, now_unix());
            assert_eq!(login(code).await, StatusCode::SEE_OTHER);
        });
        assert!(twofa::disable(&dir).unwrap());
        assert!(!auth.two_factor_enabled());
        rt.block_on(async {
            assert_eq!(login(String::new()).await, StatusCode::SEE_OTHER);
        });
        let _ = fs::remove_dir_all(dir);
    }
}
