//! Optional two-factor sign-in (TOTP). Off until the admin sets it up in Settings.
//! State is two files in the data dir: `totp.secret` (base32) and `totp.recovery` (SHA-256
//! of each unused recovery code). `dockwren disable-2fa` removes both, and any passkeys.

use super::*;
use crate::totp;

const SECRET_FILE: &str = "totp.secret";
const RECOVERY_FILE: &str = "totp.recovery";
const RECOVERY_COUNT: usize = 8;

/// Turn 2FA off from the command line (lost phone and recovery codes).
pub fn disable(data_dir: &Path) -> io::Result<bool> {
    let mut was_on = false;
    for f in [SECRET_FILE, RECOVERY_FILE, "passkeys.json"] {
        match fs::remove_file(data_dir.join(f)) {
            Ok(()) => was_on = true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(was_on)
}

impl Auth {
    pub(super) fn file(&self, name: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(name))
    }

    fn secret(&self) -> Option<Vec<u8>> {
        let text = fs::read_to_string(self.file(SECRET_FILE)?).ok()?;
        totp::from_base32(&text).filter(|s| !s.is_empty())
    }

    pub fn totp_enabled(&self) -> bool {
        self.secret().is_some()
    }

    /// A second step is required at sign-in: an authenticator app and/or a passkey.
    pub fn two_factor_enabled(&self) -> bool {
        self.totp_enabled() || self.has_passkeys()
    }

    /// True when 2FA is off, or `input` is a valid current code or an unused recovery code.
    /// With only passkeys set up, recovery codes are the typed fallback.
    pub(super) fn second_factor_ok(&self, input: &str) -> bool {
        let Some(secret) = self.secret() else {
            return !self.has_passkeys() || self.use_recovery(input);
        };
        let mut last = self.last_step.lock().unwrap();
        if let Some(step) = totp::verify(&secret, input, now_unix(), *last) {
            *last = step;
            return true;
        }
        drop(last);
        self.use_recovery(input)
    }

    fn use_recovery(&self, input: &str) -> bool {
        let Some(path) = self.file(RECOVERY_FILE) else {
            return false;
        };
        let given = sha_hex(&input.trim().to_ascii_lowercase());
        let text = fs::read_to_string(&path).unwrap_or_default();
        let mut hit = false;
        let mut keep = String::new();
        for line in text.lines() {
            // Compare every line, so the time does not depend on which one matched.
            if totp::same(line, &given) && !hit {
                hit = true;
            } else {
                keep.push_str(line);
                keep.push('\n');
            }
        }
        if hit {
            let _ = write_private(&path, &keep);
        }
        hit
    }

    fn new_recovery(&self) -> io::Result<Vec<String>> {
        let rp = self
            .file(RECOVERY_FILE)
            .ok_or_else(|| io::Error::other("no data directory"))?;
        let codes: Vec<String> = (0..RECOVERY_COUNT).map(|_| totp::recovery_code()).collect();
        let hashes: String = codes.iter().map(|c| format!("{}\n", sha_hex(c))).collect();
        write_private(&rp, &hashes)?;
        Ok(codes)
    }

    /// Recovery codes for a passkey-only setup: made once, when none exist yet (empty = kept).
    pub(super) fn ensure_recovery(&self) -> io::Result<Vec<String>> {
        let have = self
            .file(RECOVERY_FILE)
            .and_then(|p| fs::read_to_string(p).ok())
            .is_some_and(|t| !t.trim().is_empty());
        if have || self.totp_enabled() {
            return Ok(Vec::new());
        }
        self.new_recovery()
    }

    /// Recovery codes only matter while some second factor exists.
    pub(super) fn drop_recovery_if_unused(&self) {
        if !self.two_factor_enabled()
            && let Some(p) = self.file(RECOVERY_FILE)
        {
            let _ = fs::remove_file(p);
        }
    }

    pub(super) fn turn_on(&self, secret: &[u8]) -> io::Result<Vec<String>> {
        let Some(sp) = self.file(SECRET_FILE) else {
            return Err(io::Error::other("no data directory"));
        };
        let codes = self.new_recovery()?;
        write_private(&sp, &totp::base32(secret))?;
        Ok(codes)
    }
}

pub struct Setup {
    svg: String,
    key: String,
}

#[derive(Template)]
#[template(path = "twofa.html")]
struct TwofaTemplate {
    enabled: bool,
    /// A passkey is already the second step, so turning this on also asks for a recovery code.
    needs_current: bool,
    setup: Option<Setup>,
    recovery: Vec<String>,
    error: Option<&'static str>,
    available: bool,
}

fn render(
    auth: &Auth,
    setup: Option<Setup>,
    recovery: Vec<String>,
    error: Option<&'static str>,
) -> Html<String> {
    Html(
        TwofaTemplate {
            enabled: auth.totp_enabled(),
            needs_current: auth.has_passkeys(),
            setup,
            recovery,
            error,
            available: auth.dir.is_some(),
        }
        .render()
        .expect("twofa template renders"),
    )
}

fn setup_for(secret: &[u8]) -> Option<Setup> {
    let uri = totp::otpauth_uri(secret, "admin", "Dockwren");
    Some(Setup {
        svg: totp::qr_svg(&uri)?,
        key: totp::base32(secret),
    })
}

pub async fn show(State(auth): State<SharedAuth>) -> Html<String> {
    render(&auth, None, Vec::new(), None)
}

pub async fn start(State(auth): State<SharedAuth>) -> Html<String> {
    if auth.totp_enabled() || auth.dir.is_none() {
        return render(&auth, None, Vec::new(), None);
    }
    let secret = totp::new_secret();
    *auth.pending.lock().unwrap() = Some(secret.clone());
    render(&auth, setup_for(&secret), Vec::new(), None)
}

#[derive(Deserialize)]
pub struct CodeForm {
    code: String,
}

/// Turning it on: the code from the new authenticator, plus the password again (and a recovery
/// code when a passkey already is the second step), so a stolen session cannot lock the admin out.
#[derive(Deserialize)]
pub struct EnableForm {
    code: String,
    password: String,
    #[serde(default)]
    current: String,
}

#[cfg(test)]
impl CodeForm {
    pub(super) fn new(code: String) -> Self {
        Self { code }
    }
}

pub async fn enable(
    State(auth): State<SharedAuth>,
    headers: header::HeaderMap,
    Form(f): Form<EnableForm>,
) -> Html<String> {
    let Some(secret) = auth.pending.lock().unwrap().clone() else {
        return render(&auth, None, Vec::new(), Some("Start the setup again."));
    };
    let Some(step) = totp::verify(&secret, &f.code, now_unix(), 0) else {
        return render(
            &auth,
            setup_for(&secret),
            Vec::new(),
            Some("That code is not right. Check the phone's clock and try the next code."),
        );
    };
    if !auth.reauth(&headers, f.password, &f.current).await {
        return render(
            &auth,
            setup_for(&secret),
            Vec::new(),
            Some("Wrong password or code."),
        );
    }
    match auth.turn_on(&secret) {
        Ok(codes) => {
            *auth.pending.lock().unwrap() = None;
            *auth.last_step.lock().unwrap() = step;
            crate::audit::record("2fa.enable", "");
            render(&auth, None, codes, None)
        }
        Err(_) => render(
            &auth,
            None,
            Vec::new(),
            Some("Could not save the settings."),
        ),
    }
}

pub async fn turn_off(
    State(auth): State<SharedAuth>,
    headers: header::HeaderMap,
    Form(f): Form<CodeForm>,
) -> Html<String> {
    if !auth.totp_enabled() {
        return render(&auth, None, Vec::new(), None);
    }
    // Needs a current code or a recovery code, so a stolen session alone cannot remove it. The
    // guess shares the sign-in limit; without it a 6-digit code could be tried until it fits.
    let scope = auth.session_scope(&headers);
    if !auth.begin_attempt(&scope) {
        return render(
            &auth,
            None,
            Vec::new(),
            Some("Too many attempts. Try again later."),
        );
    }
    if !auth.second_factor_ok(&f.code) {
        return render(&auth, None, Vec::new(), Some("That code is not right."));
    }
    auth.record_success(&scope);
    if let Some(path) = auth.file(SECRET_FILE) {
        let _ = fs::remove_file(path);
    }
    auth.drop_recovery_if_unused();
    crate::audit::record("2fa.disable", "");
    render(&auth, None, Vec::new(), None)
}
