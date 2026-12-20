# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- CSP: web terminal page alone keeps `style-src 'unsafe-inline'` (xterm.js injects <style> at runtime); revisit if xterm gets a nonce/CSSOM-only mode. (2026-11-21)
- Hardening left: external independent review; Docker socket proxy (later); re-gate stored third-party templates at load (model_gate async, load_all sync). Roadmap: memory `hardening-roadmap`. (2026-11-21)
- Watch: `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama, build-time); drop `--ignore` when askama moves off it. Big files: `install.rs`, `template.rs`. (2026-11-21)
- BEFORE the release: reshoot the Installed screenshots (docs/screenshots/installed-*, site/shots/installed-*): the App column is gone, status has a dot, ports show `:8105`. Needs the demo VPS with 6 apps (memory `pitfalls-dockwren`, "Screenshot gallery"); `containers-*` shots are also older than the lower-case names fix. Local check tool: scratchpad `inst_table_check.py` idea (temp panel + 6 fake instances, asserts bar hidden until ticked, select-all, tick survives refresh); not in git. (2026-12-20)
- UI CONSISTENCY PASS DECIDED by the user (2026-12-20, same session as the item below; do it together with it): Overview "Running containers" and "Notifications" are plain headings (`h2.muted.sect`) with a bare table while everything above is a bordered card: put them in cards. Container names are shown 3 ways (Overview: long maroon link `dockwren-gitea-gitea-1`; Containers: plain text + pill; Installed: icon + name + dot): pick one (name without the `dockwren-` prefix and `-1`, icon, link to the container). Status has 3 forms (`.badge` pill, `.st` dot, nothing in Overview): choose one. Table frames/headers differ (sort-link headers only in Overview). Load and Disk tiles cut text with an ellipsis. Then CHECK the pages not yet looked at (Resources, Notifications, Settings tabs, Vulns, Doctor, Sessions) with one screenshot sweep for the same issues. (2026-12-20)
- UI cleanup DECIDED by the user (2026-12-20, next session, BEFORE release v0.1.152 so the screenshots are reshot once): Containers page: group rows by Compose project (`gitea`: db, gitea) instead of repeating `dockwren-<app>-<svc>-1`, running first and exited below, hide `sha256:...` image names, a chevron so rows look expandable, tighter row spacing. Cloudflare page: the page ignores its state (title "Connect your domain", intro and a primary Connect button stay when already connected): make connected a status card (Connected, zones as a list, tunnel), put Replace token and Disconnect behind a "Manage token" details, keep the 7-step guide only while not connected. (2026-12-20)
- More catalog templates: 55 in `apps/`; pick another popular app. Ruled out: Calibre-Web (needs an existing metadata.db), Hedgedoc (host + SSL flag as separate settings, Dockwren has only PUBLIC_URL). VPS test notes: memory `pitfalls-vps-templates`. (2026-12-16)
- Security recheck at each release: `scripts/image-updates.py -v`; nothing left open at 2026-12-18. Not covered: mariadb `gosu` (Go 1.24.6), nextcloud PHP. Per bump: edit pin + template `version`, `cargo build`, `scripts/bump-test.sh <app> [KEY=VALUE]` (vikunja needs ADMIN_EMAIL=...; parallel runs are fine), remove pulled images by name. (2026-12-18)
- UPS (NUT, v0.1.98), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25%, untested `dockwren setup-ups` on fresh/Ubuntu/older NUT. (2026-11-20)
- Adopt containers/Compose (phases 1+2 built, v0.1.80): open: ports claimed in .env, ProtectHome files, restore test/clone for host folders. (2026-11-18)
- Non-code: list Dockwren in awesome-selfhosted + public announcement (outward: ask the user first).
- Passkeys: reauth prompts (Passwords, terminal, updates) still take a typed code; passkeys work only on the hostname they were added on. (2026-11-17)

## Decisions (do not re-propose)
- App e-mail: SMTP is set per app (template fields, collapsed section), no panel-wide SMTP; the password is write-only and stays in the instance `.env`; test = the app's own command (`[mail_test]`), not a connection check from the panel. Live test: `~/work/tools/test_mail_ui.py`. (2026-12-16)
- Freeze prevention DONE (v0.1.113, watchdog v0.1.115, `scripts/smoke.sh` after every deploy). Clippy `significant_drop_*` lints DROPPED.
- File Browser template DROPPED (2026-11-21, upstream archived, no security fixes). Dozzle DROPPED (needs docker.sock). Excalidraw skipped (no version tags; revisit). Forgejo reserves the name admin (default user forgejo-admin).
- Multi-server over SSH: DROPPED by the user (2026-11-15).
- Name stays "Dockwren" (user, 2026-11-13), despite the pending USPTO "DOCKWARE" filing.
- Repo is public (user approved 2026-11-13); ask before any visibility change.
- Overview is htop-style since v0.1.148 (user idea 2026-12-19): graphs first, a bar per CPU thread, a sortable table of RUNNING CONTAINERS (top 10), notifications last (only critical pinned on top). Host processes (`ps`-like list from /proc) NOT built on purpose (Docker panel; /proc scan + privacy question); revisit only if the user asks. Per-container network is not in the table (rates need a second reading).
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
