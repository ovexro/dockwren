# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- Internal security audit: first pass done 2026-12-20, second and third pass done the same day (restore/snapshot/cleanup, host-folder restore, config import, direct, Cloudflare, alerts, status API, metrics, offsite, public_ui; every root helper container re-read for what it MOUNTS: backup, restore, verify, cleanup, wipe, offsite, vulnscan, none mounts more than it needs; config import was already fuzzed by proptest; fixes are in git log). Not covered: a hostile-tar fuzz of restore (the mounts bound the damage), an outside review. (2026-12-20) Audits run on Sonnet 5.5 or a stronger Sonnet, not Opus (user, 2026-12-20); keep auditing until nothing is left. v0.1.153 (signed) shipped passes 1-3. Pass 4 (2026-12-20): selfupdate, install.sh and terminal read; fixed in fb161a7 (a signed OLD release replayed under a new tag installed; the binary must now say it is the tagged release; ships in v0.1.154). Also fixed in pass 4: turning 2FA off and removing a passkey had no lockout (a stolen session could guess the 6-digit code without limit), and the lockout counted a failure only AFTER the slow password check, so parallel requests all passed it (40 of 40 checked, limit 5); attempts are now counted before the check (`begin_attempt`). Pass 5 (user chose it before the release): thirdparty.rs git fetch (https only, pinned hash, env cleared) and upstream.rs registry curl read, no finding. Open: a hostile-tar restore test, immich image recheck (ghcr 429), read with no finding: deliver (webhook/curl config: plain() URL, JSON bodies never start with @), install.rs env quoting, every reauth/second-factor call site; template.rs only through its proptests.
- xterm.js is a patched 5.5.0 (`scripts/vendor-xterm.py`, strict CSP without `unsafe-inline`): when upstream releases its own fix (xtermjs/xterm.js issue 4445, PR 6417), upgrade and drop the patch. (2026-12-20)
- Hardening left: external independent review; Docker socket proxy (later). Roadmap: memory `hardening-roadmap`. (2026-11-21)
- Watch: `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama, build-time); drop `--ignore` when askama moves off it. Big files: `install.rs`, `template.rs`. (2026-11-21)
- More catalog templates: 55 in `apps/`; pick another popular app. Ruled out: Calibre-Web (needs an existing metadata.db), Hedgedoc (host + SSL flag as separate settings, Dockwren has only PUBLIC_URL). VPS test notes: memory `pitfalls-vps-templates`. (2026-12-16)
- Security recheck at each release: `scripts/image-updates.py -v`; ghcr answers 429 for immich in a full run: check it alone. Not covered: mariadb `gosu` (Go 1.24.6), nextcloud PHP. Per bump: edit pin + template `version`, `cargo build`, `scripts/bump-test.sh <app> [KEY=VALUE]` (vikunja needs ADMIN_EMAIL=...; parallel runs are fine), remove pulled images by name. (2026-12-20)
- UPS (NUT, v0.1.98), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25%, untested `dockwren setup-ups` on fresh/Ubuntu/older NUT. (2026-11-20)
- Adopt containers/Compose (phases 1+2 built, v0.1.80): open: ports claimed in .env, ProtectHome files, restore test/clone for host folders. (2026-11-18)
- Non-code: list Dockwren in awesome-selfhosted + public announcement (outward: ask the user first).
- Passkeys: reauth prompts (Passwords, terminal, updates) still take a typed code; passkeys work only on the hostname they were added on. (2026-11-17)

## Decisions (do not re-propose)
- Sign-in with a passkey stays two-step (user, 2026-12-20): a right password leads to the passkey page, a wrong one gets 401. Accepted: hiding it would reveal the passkeys to anyone and weaken the attempt limit; audit event `login.password` records it.
- App e-mail: SMTP is set per app (template fields, collapsed section), no panel-wide SMTP; the password is write-only and stays in the instance `.env`; test = the app's own command (`[mail_test]`), not a connection check from the panel. Live test: `~/work/tools/test_mail_ui.py`. (2026-12-16)
- Freeze prevention DONE (v0.1.113, watchdog v0.1.115, `scripts/smoke.sh` after every deploy). Clippy `significant_drop_*` lints DROPPED.
- File Browser template DROPPED (2026-11-21, upstream archived, no security fixes). Dozzle DROPPED (needs docker.sock). Excalidraw skipped (no version tags; revisit). Forgejo reserves the name admin (default user forgejo-admin).
- Multi-server over SSH: DROPPED by the user (2026-11-15).
- Name stays "Dockwren" (user, 2026-11-13), despite the pending USPTO "DOCKWARE" filing.
- Repo is public (user approved 2026-11-13); ask before any visibility change.
- Overview is htop-style since v0.1.148 (user idea 2026-12-19): graphs first, a bar per CPU thread, a sortable table of RUNNING CONTAINERS (top 10), notifications last (only critical pinned on top). Host processes (`ps`-like list) NOT built on purpose (Docker panel, privacy); revisit only if the user asks.
- Cloudflare Access on `expose` is opt-in (`--access`): Bitwarden/git-HTTPS clients cannot pass an Access login.
- Notifications: ntfy/webhook + Telegram (user decision 2026-11-19; real bot test by the user later). No other channels planned.
- Home Assistant template: DROPPED (2026-11-16): needs host networking, which Dockwren refuses.
- Multi-user / roles: not wanted (2026-11-14). Single admin stays.
- Server migration: DONE via config export + `dockwren recover` (v0.1.56). Direct `dockwren migrate` DROPPED (2026-11-17), off-host covers it. The cloudflared connector is not managed by Dockwren.
- Off-host on AWS and a public status page: DROPPED (2026-11-21), low value (B2 is tested).
- DB majors NOT bumped (2026-12-15): postgres 16/17, redis 7.4, mariadb 11.8 and mysql 8.4 are supported/LTS; newer majors are short-lived or too new. Existing installs keep their DB (not in `image_pins`). Revisit when an app recommends a newer one or a new LTS appears.
- Radicale (2026-12-16): official image has only the built-in server (upstream: not for production); kept (200 parallel requests ok). Switch when the image ships cheroot/hypercorn.

## Standing
- BEFORE EVERY TAG run `scripts/docs-check.sh` and fix what it flags. UI changed: reshoot with `~/work/tools/shots_gallery.py` on a demo VPS (memory `pitfalls-dockwren`) into `docs/screenshots/` AND `site/shots/` (last 2026-12-19); Overview only from a VPS with hostname demo-server.
- NEW FEATURE = add its keyword to `scripts/features.txt` in the same release: docs-check fails until README AND site/index.html mention it.
- At every tag/wrapup with new features re-check README, GitHub description/topics, SECURITY.md, docs/TEMPLATES.md (memory public-repo-freshness).
- Seafile (in the panel, NOT installed here): to install, DNS-only A record to the Tailscale IP (Cloudflare write: confirm + infra-write marker), Caddy DNS-challenge publish, data on /mnt/backup/seafile via symlink (backups then hold the DB only: ask about restic/offsite).
- Sign-in lockout is global (5 wrong tries lock EVERY sign-in for 60 s, fixed): anyone who can reach the login page can keep the admin out by failing once a minute (an open session or `dockwren` on the server still works), and the 60 s limit allows ~7200 guesses a day. Decide: per-address lockout with doubling time, or keep. (2026-12-20)
- NEXT (user, 2026-12-20): pass 6 BEFORE the release (hostile-tar restore test in real Docker, Cloudflare/tunnel code), then release v0.1.154 with replay fix fb161a7 + sign-in limit fix 24a2e5a + whatever pass 6 finds. Local main is ahead on purpose; push after the signature. (2026-12-20)
