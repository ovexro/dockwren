# Brief for a security reviewer

This page is for someone doing an independent security review of Dockwren. It says what the panel is
trusted with, where the boundaries are, what each security promise rests on, and where to look first.
The promises themselves are in [SECURITY.md](../SECURITY.md). No independent review has been done yet.

Report findings privately (GitHub, "Security" tab, "Report a vulnerability"), not as public issues.

## What Dockwren is

A single-admin web panel for Docker on one Linux server, written in Rust (axum, server-rendered pages,
htmx). It installs apps from templates, updates and backs them up, and can publish them. It talks to the
Docker socket, so **whoever controls the panel process is root on the host**. There are no roles or
second users.

## Trust boundaries, in the order that matters

1. **Anonymous network to session.** Sign-in, the lockout, sessions, passkeys, TOTP, the status token.
2. **Session to host root.** A signed-in browser can manage Docker apps, but should not be able to get a
   host shell, a privileged container or a mount of system files by installing an app, pasting a Compose
   file, adding a template, or adopting and editing a stack. Choosing a server folder takes the password.
   Test this claim hardest.
3. **Session to something that outlasts it.** A stolen session cookie lasts at most 12 hours and should
   not be able to lock the admin out or keep receiving data afterwards.
4. **Third-party content to the host.** Templates from a git URL, pasted stacks, adopted stacks, icons,
   container logs, registry and release data shown in pages.
5. **App data to root helpers.** Backup, restore and cleanup run as root in containers on files an app
   wrote, and restore unpacks archives that may come from another server.
6. **A compromised panel process to root.** The optional systemd helpers must give it nothing more than
   their one fixed action.
7. **Supply chain.** Installer, release signing, self-update, dependencies, vendored scripts.

## Attack surface

The panel listens on `127.0.0.1:8080` by default (`DOCKWREN_BIND`).

**Without a session:** `/health`, `/login`, `/login/passkey`, `/login/code`, static assets and icons,
and `/api/status` and `/api/metrics` with a read-only bearer token made on the command line. Every other
route must refuse: `tests::every_route_that_is_not_public_refuses_an_anonymous_request` reads the routes
from the sources and asks each one.

**Writes from another origin** are refused on every route behind the session
(`tests::every_protected_post_refuses_a_foreign_origin`); the separate routers (terminal, OS updates,
self-update, weather) check for themselves. The cookie is `HttpOnly`, `SameSite=Strict`, and `Secure`
when configured.

**Asks for the password again** (plus a code when two-factor is on): web terminal (switching it on and
each open), OS updates (switching on and each run), panel self-update, showing or rotating an app's
password, config export download, turning two-factor on, adding a passkey, changing the off-host backup
target, giving an app a server folder other than the suggested one, any change to an adopted stack.
Turning two-factor off or removing a passkey asks for a current or recovery code. Making new recovery
codes asks for the password and second factor. Where a code is asked for, a passkey assertion is
accepted instead (`Auth::second_factor`): its challenge is single-use, tied to the session and the
hostname, and it replaces the code only, never the password.

**A session alone is enough**, by design today, for everything else. Worth weighing: installing apps and
pasted or adopted stacks, adding third-party templates, stopping and deleting apps with their data,
restoring over an app, connecting a Cloudflare token and publishing apps, changing notification channels
or silencing them, registry logins, backup schedules, pruning images and volumes.

## What runs as root

| What | When | Where |
|---|---|---|
| `dockwren self-update --on-start` (`ExecStartPre=+` in the unit) | every panel start; acts only if `selfupdate.requested` exists | `selfupdate.rs`, `install.sh` |
| OS update script, started by a path unit | the panel creates `osupdate.trigger`; only after `dockwren setup-osupdate` | `osupdate.rs` |
| `dockwren smart-collect` on a timer | hourly; only after `setup-smart` | `smart.rs` |
| `dockwren setup-ups` | run by hand | `upssetup.rs` |
| Helper containers for backup, restore, verify, cleanup | per job; no network, all capabilities dropped except those in `HELPER_LIMITS`, only data folders mounted | `backup/`, `restoretest.rs` |
| `restic` container (`--user 0`, `no-new-privileges`, networked, capabilities not dropped) | off-host copies; sees its state folder and the folder being copied | `offsite.rs` |
| Trivy container (networked) | image scans; sees only its cache | `vulnscan.rs` |

The panel itself runs as user `dockwren` in the `docker` group under a restrictive systemd unit
(`install.sh`). The group membership alone is root-equivalent, so the sandbox limits mistakes, not a
determined attacker who already has code execution in the panel.

## Data at rest

The data directory is mode 0700. It holds the admin password (Argon2id), sessions and recovery codes
(hashed), the status token (hashed), and **in plain text**: the TOTP secret, off-host credentials and
repository password, the Cloudflare token, notification channel secrets and every app's `.env`. Compose
and restic need to read them.

## Outbound connections

GitHub (releases, self-update), image registries and Docker Hub tag lists, the Trivy database,
`api.cloudflare.com`, `api.ipify.org` (direct HTTPS), `www.cloudflare.com` and `github.com` (online
check), Open-Meteo (weather, off until a city is set), and what you configure: ntfy, webhook, Telegram,
the restic target, private registries. HTTP requests go through `curl` as a subprocess.

## Claims and where to check them

| Claim | Code | Tests |
|---|---|---|
| Pasted stacks are checked on the model Docker Compose resolves, against an allow-list | `stack.rs` | `stack::` (includes property tests) |
| Third-party templates are pinned to a commit, gated, and re-checked when stored copies change | `thirdparty.rs` | `thirdparty::` |
| System folders are never mounted, other server folders need the password, judged on the model Docker resolves | `hostfolders.rs` | `hostfolders::`, `tests::a_server_folder_`, `update::tests::a_third_party_update_` |
| Adopting a stack cannot mount what it should not | `adopt.rs` | `adopt::` |
| Helpers cannot be fed a symlink or path out of the instance folder | `backup/` | `backup::tests` |
| Attempts are counted before they are checked; lockout doubles; a stranger cannot lock out a known address | `auth/limiter.rs` | `auth::limiter::` |
| Sessions are stored hashed and end when the password changes | `auth.rs` | `auth::tests` |
| Passkey registration and assertion checks (our own WebAuthn code, ES256 only) | `auth/passkey.rs` | `auth::passkey::` |
| A released binary installs only with a valid ed25519 signature; an older one replayed under a new tag does not | `selfupdate.rs`, `install.sh`, `scripts/sign-release.sh` | `selfupdate::` |
| Config exports are encrypted and hostile contents cannot write outside the data folder | `configbundle.rs` | `configbundle::` |
| Strict CSP and security headers on every response | `routes.rs` | `tests::security_headers_on_every_response` |
| Terminal only inside containers of apps Dockwren installed | `terminal.rs` | `terminal::`, `tests::terminal_` |

## Known limits (no need to report these as new)

- The installer is read from the `main` branch. The release signature protects self-update and installs
  made with a genuine installer; someone who controls the GitHub account can change what a new install
  runs.
- The signing key cannot be rotated without a new installer and binary.
- With a passkey registered, the sign-in page tells a right password from a wrong one. Hiding it would
  show the passkeys to anyone and weaken the attempt limit; each case is in the audit log.
- Third-party template checks are not a sandbox: an approved image runs whatever it contains.
- `cargo audit` ignores RUSTSEC-2026-0374 (a build-time dependency of the template engine).

## Where to look first

1. `stack.rs`, `thirdparty.rs`, `adopt.rs`, `hostfolders.rs`: any Compose spelling, setting value or
   sequence of steps that passes the checks and reaches the host. The folder list is a deny list, and a
   link created after the check is not seen.
2. `backup/` and `restoretest.rs`: what a hostile app or archive can make a root helper do. Look at what
   each helper **mounts**, not only at its arguments.
3. `auth/`: the WebAuthn parsing, the limiter, and client address handling (`proxy_claim`): which
   forwarding headers are believed, from whom, and what depends on them.
4. `selfupdate.rs`, `osupdate.rs` and `install.sh`: everything a compromised panel can write that root
   later reads.
5. The session-only actions listed above: which of them should ask again.

## Trying it

Use a throwaway virtual machine: the panel controls Docker.

```sh
cargo build
export DOCKWREN_DATA=$HOME/dockwren-review DOCKWREN_BIND=127.0.0.1:8081
target/debug/dockwren set-password   # prints the admin password once
target/debug/dockwren                # open http://localhost:8081
cargo test                           # scripts/check.sh runs fmt, clippy and tests
```

## What has been done internally

Read-only audit passes over all source files, fixes released with tests, property tests on the parsers of
hostile input, `cargo audit` and `cargo deny` in CI, `unsafe` forbidden. The passes were not exhaustive:
later ones found problems in code an earlier one had accepted, so treat "audited" as a hint, not as proof.
