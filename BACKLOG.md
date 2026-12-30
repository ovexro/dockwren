# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open

- UX audit, last step, waits on the user: try dialogs, the Back button and forms on a real phone. Verified open 2026-12-24
- To consider: a just-published app can be visited by strangers within minutes (seen on the test VPS); apps whose first account is made in the browser (memos note says so) could be claimed. Should publishing warn? Not checked which apps. Verified open 2026-12-24
- More catalog templates (64 in `apps/`). Ruled out: Calibre-Web, Hedgedoc, SearXNG, PhotoPrism (date-only tags). Verified open 2026-12-24
- Security recheck per release: `scripts/image-updates.py -v` (immich 429s: `--majors immich`; same-tag rebuilds: `--digests`), `cargo audit`, `cargo deny`; by hand mariadb `gosu`, nextcloud PHP. Per bump: pin, `version`, `scripts/bump-test.sh`. NEXT TASK: 18 bumps left out of v0.1.188, security notes on beszel, etherpad, firefly-iii, kimai, lubelogger, ntfy, paperless-ai, trilium, uptime-kuma, wikijs; n8n 3.8 is still a pre-release. Verified open 2026-12-30
- Host backup watch reads ONE status file, so a weekly repository check that fails tells nobody. User did not pick it (2026-12-30); ask before building. Verified open 2026-12-30
- xterm.js patched 5.5.0 (`scripts/vendor-xterm.py`, strict CSP): drop when xtermjs/xterm.js PR 6417 ships. Verified open 2026-12-22
- `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama): drop when askama moves off it. Big files: `install.rs`, `template.rs`. Verified open 2026-12-22
- UPS (NUT), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25%, `dockwren setup-ups` on fresh/Ubuntu/older NUT.
- awesome-selfhosted NOT before 2027-03-13; their rules ban agent-written entries: the USER writes `software/dockwren.yml`, I only review. Announce only after asking.

## Decisions (do not re-propose)
- Docker socket proxy DROPPED (user, 2026-12-24): the panel needs create + start with mounts, so a path filter stops nothing, and a body-checking proxy is bypassed by a link swap (reproduced, Docker 26.1.5). Rootless Docker offered, not chosen.
- A passkey confirms an action in place of the code only; the password stays (user, 2026-12-23).
- Backups pause the app (`docker pause`, not `compose stop`) and wait for its health check afterwards (user, 2026-12-23, v0.1.178). Adopted stacks keep stop/start. Live proof: `~/work/tools/dockwren_sqlite_backup_test.py` (test VPS).
- Outside security review: DROPPED by the user (2026-12-22); audits stay internal. `docs/SECURITY-REVIEW.md` stays for anyone who wants to look.
- Menu (user picked from variants, 2026-12-24): Cloudflare is a Settings tab of its own, Disk usage a second tab of Resources (the graphs stay one long page).
- UX left on purpose (2026-12-21): third-party templates without `category` show only under All.
- Password again only for what outlasts a session or reaches the server's files (user, 2026-12-22): 2FA on, passkey add, off-host target, a server folder other than the suggested one, editing an adopted stack. NOT for notification channels, Cloudflare connect, installs or deletes.
- Phone bottom bar keeps short names (user, 2026-12-22): the full ones do not fit at 390 px (measured).
- Sign-in with a passkey stays two-step (user, 2026-12-20): right password leads to the passkey page, wrong one gets 401; hiding it would reveal passkeys and weaken the attempt limit.
- App e-mail: SMTP is set per app (template fields), no panel-wide SMTP. Live test: `~/work/tools/test_mail_ui.py`. (2026-12-16)
- Clippy `significant_drop_*` lints DROPPED (the freeze is fixed since v0.1.113/115).
- File Browser template DROPPED (2026-11-21, upstream archived, no security fixes). Dozzle DROPPED (needs docker.sock). Excalidraw skipped (no version tags; revisit). Forgejo reserves the name admin (default user forgejo-admin).
- Multi-server over SSH: DROPPED by the user (2026-11-15).
- Name stays "Dockwren" (user, 2026-11-13), despite the pending USPTO "DOCKWARE" filing.
- Repo is public (user approved 2026-11-13); ask before any visibility change.
- Overview (htop-style since v0.1.148): running containers only; host process list NOT built on purpose (privacy).
- Cloudflare Access on `expose` is opt-in (`--access`): Bitwarden/git-HTTPS clients cannot pass an Access login.
- Notifications: ntfy/webhook + Telegram only (user, 2026-11-19; real bot test by the user later).
- Home Assistant template: DROPPED (2026-11-16): needs host networking, which Dockwren refuses.
- Multi-user / roles: not wanted (2026-11-14). Single admin stays.
- Overview weather = Open-Meteo, opt-in city, no key (user, 2026-12-21).
- `dockwren migrate` DROPPED (2026-11-17): config export + `dockwren recover` covers it.
- Off-host on AWS and a public status page: DROPPED (2026-11-21).
- DB majors NOT bumped (2026-12-15): postgres 16/17, redis 7.4, mariadb 11.8, mysql 8.4 are LTS; revisit when an app recommends a newer one.
- Radicale kept (2026-12-16) with its built-in server; switch when the image ships cheroot/hypercorn.

## Standing
- After any UI change: `~/work/tools/dockwren_style_audit.py` (`.panel h3` divider margin is intended), tab shots `dockwren_tabshots.py`; one-row field+button inline, else Save below.
- UI changed before a tag: reshoot with `shots_gallery.py` on a demo VPS named demo-server into `docs/screenshots/` AND `site/shots/` (memory `pitfalls-dockwren`; last full 2026-12-21, Overview 2026-12-22).
- NEW FEATURE = add its keyword to `scripts/features.txt` in the same release: docs-check fails until README AND site/index.html mention it.
- Seafile (in panel, NOT installed here): to install, DNS-only A record to the Tailscale IP (Cloudflare write: confirm + infra-write marker), Caddy DNS-challenge, data on /mnt/backup/seafile via symlink (backups then hold the DB only: ask about restic/offsite).
- Immich v4 upgrade untested on a real library / big DB (pg_upgrade needs disk ~ DB size). (2026-12-21)
