# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- Internal security audit DONE (passes 1-12, fixes in `git log` v0.1.153-158); only an outside review is left (Hardening). (2026-12-20)
- UI: after any UI change re-run `~/work/tools/dockwren_style_audit.py` (`.panel h3` divider margin is intentional). Rows + reshot README shots shipped in v0.1.161. (2026-12-20)
- Same-tag rebuilds: `scripts/image-updates.py --digests` (done) lists tags pulled on THIS host whose registry digest changed (wordpress 7.2.0 + cli-3.0.1 on 2026-12-20). v0.1.162 released (Vaultwarden 1.38.0: V2 encryption breaks clients <2026.10.1). Unreleased, deployed here (v0.1.163): Notifications, Overview, Settings Notifications/System/Backups restyled; System done. Tabs left to review: Security, General; Backups/Updates button placement differs (Save below, Download inline). Not bumped: dashy 4.10.8, paperless-ai 4.12. (2026-12-21)
- xterm.js is a patched 5.5.0 (`scripts/vendor-xterm.py`, strict CSP): drop the patch when upstream ships its own fix (xtermjs/xterm.js issue 4445, PR 6417). (2026-12-20)
- Hardening left: external independent review; Docker socket proxy (later). (2026-11-21)
- Watch: `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama, build-time); drop `--ignore` when askama moves off it. Big files: `install.rs`, `template.rs`. (2026-11-21)
- More catalog templates: 57 in `apps/` (Kimai + Wallabag in v0.1.160; untested: invoices, plugins, mail, saving an article). Pick another popular app. Ruled out: Calibre-Web, Hedgedoc, SearXNG (daily date-hash tags, no semver for the pin). (2026-12-16)
- Security recheck at each release: `scripts/image-updates.py -v`; ghcr sometimes answers 429 for immich in a full run: check it alone (`image-updates.py --majors immich`). Manual (checked 2026-12-20, nothing to bump): mariadb `gosu` 1.20 (Go 1.24.6), nextcloud PHP. Per bump: pin + template `version`, `scripts/bump-test.sh <app> [KEY=VALUE]` (vikunja needs ADMIN_EMAIL), remove pulled images by name. (2026-12-20)
- UPS (NUT, v0.1.98), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25%, untested `dockwren setup-ups` on fresh/Ubuntu/older NUT. (2026-11-20)
- Adopt containers/Compose (v0.1.80): open: ports claimed in .env, ProtectHome files, restore test/clone for host folders. (2026-11-18)
- Non-code: awesome-selfhosted entry NOT before 2027-03-13 (needs a release over 4 months old; v0.1.0 = 2026-11-13). Their CONTRIBUTING bans agent-written entries: the USER writes `software/dockwren.yml`, I only review. Announce publicly only after asking. (2026-12-20)
- Passkeys: reauth prompts (Passwords, terminal, updates) still take a typed code; passkeys work only on the hostname they were added on. (2026-11-17)

## Decisions (do not re-propose)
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
- Server migration: DONE via config export + `dockwren recover` (v0.1.56); `dockwren migrate` DROPPED (2026-11-17).
- Off-host on AWS and a public status page: DROPPED (2026-11-21).
- DB majors NOT bumped (2026-12-15): postgres 16/17, redis 7.4, mariadb 11.8, mysql 8.4 are LTS; revisit when an app recommends a newer one.
- Radicale kept (2026-12-16) with its built-in server; switch when the image ships cheroot/hypercorn.

## Standing
- BEFORE EVERY TAG run `scripts/docs-check.sh` and fix what it flags. UI changed: reshoot with `~/work/tools/shots_gallery.py` on a demo VPS (memory `pitfalls-dockwren`) into `docs/screenshots/` AND `site/shots/` (last 2026-12-19); Overview only from a VPS with hostname demo-server.
- NEW FEATURE = add its keyword to `scripts/features.txt` in the same release: docs-check fails until README AND site/index.html mention it.
- At every tag/wrapup with new features re-check README, GitHub description/topics, SECURITY.md, docs/TEMPLATES.md (memory public-repo-freshness).
- Seafile (in the panel, NOT installed here): to install, DNS-only A record to the Tailscale IP (Cloudflare write: confirm + infra-write marker), Caddy DNS-challenge publish, data on /mnt/backup/seafile via symlink (backups then hold the DB only: ask about restic/offsite).
- Immich v4 (template v5, Postgres 19 `-upgrade` image) shipped v0.1.159; upgrade, rollback and PG14-dump restore tested. Untested: real library, big DB (pg_upgrade needs disk about the DB size). Optional: plain `19-...` tag. (2026-12-21)
