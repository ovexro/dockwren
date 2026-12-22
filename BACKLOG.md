# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- Hardening: outside independent review (brief ready: `docs/SECURITY-REVIEW.md`, 2026-12-22; finding a reviewer is the open part); Docker socket proxy (later). Internal audit done (passes 1-12, v0.1.153-158).
- Look again at which forwarding headers are believed behind a proxy that is not Cloudflare (`auth::proxy_claim`; low). (2026-12-22)
- UX leftovers, left on purpose (2026-12-21): Resources page is 2263 px (tabs only if the user finds it long); third-party templates without `category` show only under All.
- After any UI change: `~/work/tools/dockwren_style_audit.py` (`.panel h3` divider margin is intentional); button rule: one-row field+button inline, else Save below; tab shots `dockwren_tabshots.py`.
- Same-tag rebuilds: `image-updates.py --digests` shows them (wordpress 7.2.0, cli-3.0.1 retested OK 2026-12-21); repeat for the next one.
- xterm.js is a patched 5.5.0 (`scripts/vendor-xterm.py`, strict CSP): drop the patch when upstream ships its own fix (xtermjs/xterm.js issue 4445, PR 6417). (2026-12-20)
- Watch: `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama, build-time); drop `--ignore` when askama moves off it. Big files: `install.rs`, `template.rs`. (2026-11-21)
- More catalog templates: 62 in `apps/` (Beszel: hub only, agent needs its key). Pick another popular app. Ruled out: Calibre-Web, Hedgedoc, SearXNG, PhotoPrism (date-only tags). Pin bumps tested with `bump-test.sh` (Metabase, PrivateBin, Tandoor, Beszel, paperless-ngx, Immich). (2026-12-21)
- Security recheck at each release: `scripts/image-updates.py -v` (immich often 429s: `--majors immich`), `cargo audit`, `cargo deny`. Manual (nothing to bump 2026-12-21): mariadb `gosu` 1.20, nextcloud PHP. Per bump: pin + template `version`, `scripts/bump-test.sh <app> [KEY=VALUE]` (ADMIN_EMAIL: vikunja/kimai, SITE_OWNER: firefly-iii), remove test leftovers by name.
- UPS (NUT, v0.1.98), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25%, untested `dockwren setup-ups` on fresh/Ubuntu/older NUT. (2026-11-20)
- Non-code: awesome-selfhosted entry NOT before 2027-03-13 (first release must be over 4 months old; v0.1.0 = 2026-11-13). Their CONTRIBUTING bans agent-written entries: the USER writes `software/dockwren.yml`, I only review. Announce publicly only after asking. (2026-12-20)
- Passkeys: reauth prompts (Passwords, terminal, updates) still take a typed code; passkeys work only on the hostname they were added on. (2026-11-17)

## Decisions (do not re-propose)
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
- BEFORE EVERY TAG run `scripts/docs-check.sh` and fix what it flags. UI changed: reshoot with `shots_gallery.py` on a demo VPS (memory `pitfalls-dockwren`) into `docs/screenshots/` AND `site/shots/` (last full 2026-12-21, Overview 2026-12-22); Overview only from a VPS named demo-server.
- NEW FEATURE = add its keyword to `scripts/features.txt` in the same release: docs-check fails until README AND site/index.html mention it.
- At every tag/wrapup with new features re-check README, GitHub description/topics, SECURITY.md, docs/TEMPLATES.md (memory public-repo-freshness).
- Seafile (in panel, NOT installed here): to install, DNS-only A record to the Tailscale IP (Cloudflare write: confirm + infra-write marker), Caddy DNS-challenge, data on /mnt/backup/seafile via symlink (backups then hold the DB only: ask about restic/offsite).
- Immich v4 upgrade untested on a real library / big DB (pg_upgrade needs disk ~ DB size). (2026-12-21)
