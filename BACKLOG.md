# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- Internal security audit DONE (passes 1-12, `git log` v0.1.153-158); only the outside review is left (Hardening). (2026-12-20)
- UX audit 2026-12-21 (fixed in 88b78ea, not released): left open on purpose: phone bottom bar uses short names (Docker/Stats/Alerts/Cloud; the full names do not fit 7 tabs at 390 px); links (7) and `.st` badges (6) differ only by the text size of their container, left as is; Config export always shows "2FA code (if on)" (page.html is static); no filter on Containers/Apps (new feature, only if asked). Scratch review script: `ux_review.py` (not in tools yet). (2026-12-21)
- UI: after any UI change re-run `~/work/tools/dockwren_style_audit.py` (`.panel h3` divider margin is intentional). (2026-12-20)
- Same-tag rebuilds: `image-updates.py --digests` shows them (wordpress 7.2.0, cli-3.0.1: retested OK 2026-12-21; recipe: fresh install pulls the new digest, login, wp-cli, backup/verify/restore; repeat for the next one). Button rule: one-row field+button inline, else Save below; tab shots: `dockwren_tabshots.py`. (2026-12-21)
- UX review done, shots re-shot 2026-12-21 (demo VPS: `~/work/tools/dockwren_demo_setup.sh`). Resources page is 2263 px: tabs only if the user finds it too long. Third-party templates without `category` show only under All. (2026-12-21)
- xterm.js is a patched 5.5.0 (`scripts/vendor-xterm.py`, strict CSP): drop the patch when upstream ships its own fix (xtermjs/xterm.js issue 4445, PR 6417). (2026-12-20)
- Hardening left: external independent review; Docker socket proxy (later). (2026-11-21)
- Watch: `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama, build-time); drop `--ignore` when askama moves off it. Big files: `install.rs`, `template.rs`. (2026-11-21)
- More catalog templates: 62 in `apps/` (Beszel: hub only, agent needs its key) (`dockwren update` after a pin bump tested for Metabase, PrivateBin, Tandoor, Beszel, paperless-ngx 3.6.3, Immich v4.0.1 on 2026-12-21 via bump-test.sh; the last three are pushed but NOT released). Pick another popular app. Ruled out: Calibre-Web, Hedgedoc, SearXNG, PhotoPrism (date-only tags). (2026-12-21)
- Security recheck at each release: `scripts/image-updates.py -v` (immich often 429s: `--majors immich`). Manual (checked 2026-12-21, nothing to bump): mariadb `gosu` 1.20, nextcloud PHP. Per bump: pin + template `version`, `scripts/bump-test.sh <app> [KEY=VALUE]` (ADMIN_EMAIL: vikunja/kimai, SITE_OWNER: firefly-iii), remove test leftovers by name. (2026-12-21)
- UPS (NUT, v0.1.98), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25%, untested `dockwren setup-ups` on fresh/Ubuntu/older NUT. (2026-11-20)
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
- Overview clock/weather (user asked 2026-12-21): time/date from the browser; weather = Open-Meteo, opt-in (city in Settings → General), fetched by the panel, no key; test `~/work/tools/dockwren_weather_test.py` (live network).
- Server migration: DONE via config export + `dockwren recover` (v0.1.56); `dockwren migrate` DROPPED (2026-11-17).
- Off-host on AWS and a public status page: DROPPED (2026-11-21).
- DB majors NOT bumped (2026-12-15): postgres 16/17, redis 7.4, mariadb 11.8, mysql 8.4 are LTS; revisit when an app recommends a newer one.
- Radicale kept (2026-12-16) with its built-in server; switch when the image ships cheroot/hypercorn.

## Standing
- BEFORE EVERY TAG run `scripts/docs-check.sh` and fix what it flags. UI changed: reshoot with `shots_gallery.py` on a demo VPS (memory `pitfalls-dockwren`) into `docs/screenshots/` AND `site/shots/` (last 2026-12-19); Overview only from a VPS named demo-server.
- NEW FEATURE = add its keyword to `scripts/features.txt` in the same release: docs-check fails until README AND site/index.html mention it.
- At every tag/wrapup with new features re-check README, GitHub description/topics, SECURITY.md, docs/TEMPLATES.md (memory public-repo-freshness).
- Seafile (in panel, NOT installed here): to install, DNS-only A record to the Tailscale IP (Cloudflare write: confirm + infra-write marker), Caddy DNS-challenge, data on /mnt/backup/seafile via symlink (backups then hold the DB only: ask about restic/offsite).
- Immich v4 (template v5, Postgres 19 `-upgrade` image) shipped v0.1.159, upgrade/rollback tested. Untested: real library, big DB (pg_upgrade needs disk ~ DB size). (2026-12-21)
