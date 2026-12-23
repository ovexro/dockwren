# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- RELEASE pending: the n8n data-loss fix (src/repair.rs) is committed and proven on a VPS, not released; users lose data until they update. Release notes must say: update n8n after updating the panel. Verified open 2026-12-23
- Audit suspects to settle: wikijs anonymous volumes content/repo, stirling /pipeline + /customFiles, seafile folders, firefly oauth keys after recreate, kimai /opt/kimai/var, jellyfin DataProtection keys. Verified open 2026-12-23
- DEFECT (2026-12-23, proven through the panel on memos: 8/8 backups "success" with a corrupt DB at a write every 0.02 s, 8/8 intact at 0.3 s): live SQLite is tarred with BusyBox tar; GNU tar fails the backup instead. ~38 templates keep SQLite in backup paths. Fix (decided, see Decisions): pause the app while archiving files. Verified open 2026-12-23
- Backup coverage audit (user, 2026-12-23): 61 templates installed and backed up on a VPS, `docker diff` + anonymous volumes checked; left: the suspects below and marker restores for them. Keep the sweep as a script (bump-test could fail on a database outside the mounts). Verified open 2026-12-23
- Docker socket proxy exposing only the API calls the panel needs (the socket is root-equivalent); later, big. Verified open 2026-12-22
- More catalog templates (62 in `apps/`). Ruled out: Calibre-Web, Hedgedoc, SearXNG, PhotoPrism (date-only tags). Verified open 2026-12-22
- Security recheck per release: `scripts/image-updates.py -v` (immich 429s: `--majors immich`; same-tag rebuilds: `--digests`), `cargo audit`, `cargo deny`; by hand mariadb `gosu`, nextcloud PHP. Per bump: pin + template `version`, `scripts/bump-test.sh <app> [KEY=VALUE]` (ADMIN_EMAIL: vikunja/kimai, SITE_OWNER: firefly-iii). Waiting for upstream release notes: grafana 13.4.1, dashy 4.10.10 (on Docker Hub 2026-12-22); n8n 3.8.0 is a prerelease.
- xterm.js patched 5.5.0 (`scripts/vendor-xterm.py`, strict CSP): drop when xtermjs/xterm.js PR 6417 ships. Verified open 2026-12-22
- `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama): drop when askama moves off it. Big files: `install.rs`, `template.rs`. Verified open 2026-12-22
- Passkeys: reauth prompts (Passwords, terminal, updates) still take a typed code; passkeys work only on the hostname they were added on.
- UPS (NUT), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25%, `dockwren setup-ups` on fresh/Ubuntu/older NUT.
- awesome-selfhosted NOT before 2027-03-13; their rules ban agent-written entries: the USER writes `software/dockwren.yml`, I only review. Announce only after asking.

## Decisions (do not re-propose)
- SQLite-safe backups (user, 2026-12-23): `docker pause` the app while its files are archived (dumps first, unpause on every path), not `compose stop`; still to be tested. Release v0.1.177 with the n8n fix FIRST, alone.
- Outside security review: DROPPED by the user (2026-12-22); audits stay internal. `docs/SECURITY-REVIEW.md` stays for anyone who wants to look.
- UX left on purpose (2026-12-21): long Resources page (tabs only if the user asks); third-party templates without `category` show only under All.
- Password again only for what outlasts a session or reaches the server's files (user, 2026-12-22): 2FA on, passkey add, off-host target, a server folder other than the suggested one, editing an adopted stack. NOT for notification channels, Cloudflare connect, installs or deletes.
- Phone bottom bar keeps short names (user, 2026-12-22): the full ones do not fit at 390 px (measured).
- Sign-in with a passkey stays two-step (user, 2026-12-20): a right password leads to the passkey page, a wrong one gets 401. Accepted: hiding it would reveal the passkeys to anyone and weaken the attempt limit; audit event `login.password` records it.
- App e-mail: SMTP is set per app (template fields), no panel-wide SMTP; test = the app's own `[mail_test]`. Live test: `~/work/tools/test_mail_ui.py`. (2026-12-16)
- Freeze prevention DONE (v0.1.113, watchdog v0.1.115, `scripts/smoke.sh` after every deploy). Clippy `significant_drop_*` lints DROPPED.
- File Browser template DROPPED (2026-11-21, upstream archived, no security fixes). Dozzle DROPPED (needs docker.sock). Excalidraw skipped (no version tags; revisit). Forgejo reserves the name admin (default user forgejo-admin).
- Multi-server over SSH: DROPPED by the user (2026-11-15).
- Name stays "Dockwren" (user, 2026-11-13), despite the pending USPTO "DOCKWARE" filing.
- Repo is public (user approved 2026-11-13); ask before any visibility change.
- Overview is htop-style since v0.1.148: running containers only; host processes (`ps`-like list) NOT built on purpose (privacy); revisit only if the user asks.
- Cloudflare Access on `expose` is opt-in (`--access`): Bitwarden/git-HTTPS clients cannot pass an Access login.
- Notifications: ntfy/webhook + Telegram (user decision 2026-11-19; real bot test by the user later). No other channels planned.
- Home Assistant template: DROPPED (2026-11-16): needs host networking, which Dockwren refuses.
- Multi-user / roles: not wanted (2026-11-14). Single admin stays.
- Overview clock/weather (user asked 2026-12-21): time/date from the browser; weather = Open-Meteo, opt-in (city in Settings → General), fetched by the panel, no key; tests `dockwren_weather_test.py` (live network), `dockwren_filter_test.py`.
- Server migration: DONE via config export + `dockwren recover` (v0.1.56); `dockwren migrate` DROPPED (2026-11-17).
- Off-host on AWS and a public status page: DROPPED (2026-11-21).
- DB majors NOT bumped (2026-12-15): postgres 16/17, redis 7.4, mariadb 11.8, mysql 8.4 are LTS; revisit when an app recommends a newer one.
- Radicale kept (2026-12-16) with its built-in server; switch when the image ships cheroot/hypercorn.

## Standing
- After any UI change: `~/work/tools/dockwren_style_audit.py` (`.panel h3` divider margin is intended), tab shots `dockwren_tabshots.py`; one-row field+button inline, else Save below.
- BEFORE EVERY TAG run `scripts/docs-check.sh` and fix what it flags. UI changed: reshoot with `shots_gallery.py` on a demo VPS (memory `pitfalls-dockwren`) into `docs/screenshots/` AND `site/shots/` (last full 2026-12-21, Overview 2026-12-22); Overview only from a VPS named demo-server.
- NEW FEATURE = add its keyword to `scripts/features.txt` in the same release: docs-check fails until README AND site/index.html mention it.
- At every tag/wrapup with new features re-check README, GitHub description/topics, SECURITY.md, docs/TEMPLATES.md (memory public-repo-freshness).
- Seafile (in panel, NOT installed here): to install, DNS-only A record to the Tailscale IP (Cloudflare write: confirm + infra-write marker), Caddy DNS-challenge, data on /mnt/backup/seafile via symlink (backups then hold the DB only: ask about restic/offsite).
- Immich v4 upgrade untested on a real library / big DB (pg_upgrade needs disk ~ DB size). (2026-12-21)
