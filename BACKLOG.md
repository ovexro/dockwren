# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- CSP: web terminal page alone keeps `style-src 'unsafe-inline'` (xterm.js injects <style> at runtime); revisit if xterm gets a nonce/CSSOM-only mode. (2026-11-21)
- Hardening left: external independent review; Docker socket proxy (later); optional re-gate of stored third-party templates at load (model_gate async, load_all sync). Roadmap: memory hardening-roadmap. (2026-11-21)
- Watch: `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama, build-time); drop `--ignore` when askama moves off it. Big files if wanted: `install.rs`, `template.rs`. (2026-11-21)
- CSS follow-ups (audit 2026-12-19; quick fixes shipped, tokens, shared card/label/button groups done; verify any change with `~/work/tools/css_diff.py` (computed-style diff old vs new CSS) and shots.py): `.row button` height is a magic number (2.5625rem); global `td:last-child` right-align needs 5 overrides; mobile `table{display:block}` drops table semantics; `form p > br{display:none}` hack (fix the `<br>` in field.html, notify_channels, stack_form); nav text .66rem and `.count` .6rem too small (the only literal font-sizes left); split the file by component (base/layout/components/pages, concatenated in assets.rs); `site/index.html` copies the `:root` tokens; catalog rows wrap raggedly (name, description, button not aligned). (2026-12-19)
- More catalog templates: 54 in `apps/` (Dashy shipped in v0.1.147, Homarr + Karakeep in v0.1.146; Calibre-Web ruled out: the image has no blank Calibre library, it needs an existing metadata.db; Hedgedoc ruled out: needs host + SSL flag as separate settings, Dockwren has only PUBLIC_URL; next ideas: pick another popular app); pick a popular app. VPS test notes: memory `pitfalls-vps-templates`. (2026-12-16)
- Security recheck at each release: `scripts/image-updates.py -v` (flags notes that mention security). Not covered: mariadb 11.8.10 `gosu` (Go 1.24.6, fix 1.24.13), nextcloud PHP. Per bump: edit pin + template `version`, `cargo build`, `scripts/bump-test.sh <app> [KEY=VALUE]` (vikunja needs ADMIN_EMAIL=...; the 5 apps run in parallel fine), remove pulled images by name. v0.1.143 bumped the 5 with security notes, v0.1.144 the other 7 (n8n, forgejo, gitea, immich, paperless, stirling, wallos); nothing left open at 2026-12-18. When running bump-test.sh in parallel, SSH_PORT is now fixed too. (2026-12-18)
- UPS (NUT, v0.1.98), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25%, untested `dockwren setup-ups` on fresh/Ubuntu/older NUT. (2026-11-20)
- Adopt containers/Compose (phases 1+2 built, v0.1.80): open: ports claimed in .env, ProtectHome files, restore test/clone for host folders. (2026-11-18)
- Non-code: list Dockwren in awesome-selfhosted + public announcement (outward: ask the user first).
- Passkeys: reauth prompts (Passwords, terminal, updates) still take a typed code; passkeys work only on the hostname they were added on. (2026-11-17)

## Decisions (do not re-propose)
- App e-mail: SMTP is set per app (template fields, collapsed section), no panel-wide SMTP; the password is write-only and stays in the instance `.env`; test = the app's own command (`[mail_test]`), not a connection check from the panel. Live test: `~/work/tools/test_mail_ui.py`. (2026-12-16)
- Freeze prevention DONE (v0.1.113 fix, v0.1.115 watchdog, `scripts/smoke.sh` after every deploy). Clippy `significant_drop_*` lints DROPPED. Existing installs get the watchdog drop-in via `sudo dockwren self-update` or re-running install.sh.
- File Browser template DROPPED (2026-11-21, upstream archived, no security fixes). Dozzle DROPPED (needs docker.sock). Excalidraw skipped (no version tags; revisit). Forgejo reserves the name admin (default user forgejo-admin).
- Vikunja template: in since v0.1.137 (dropped 2026-11-20 only for the tar-less image; the probed backup helper fixed that).
- Multi-server over SSH: DROPPED by the user (2026-11-15).
- Name stays "Dockwren" (user, 2026-11-13), despite the pending USPTO "DOCKWARE" filing.
- Repo is public (user approved 2026-11-13); ask before any visibility change.
- Overview is htop-style since v0.1.148 (user idea 2026-12-19): graphs first, a bar per CPU thread, a sortable table of RUNNING CONTAINERS (top 10), notifications last (only critical pinned on top). Host processes (`ps`-like top list from /proc) NOT built on purpose: Dockwren is a Docker panel, it would add a /proc scan and a privacy/size question; revisit only if the user asks. Per-container network is not in the table (docker stats rates need a second reading).
- Cloudflare Access on `expose` is opt-in (`--access`): Bitwarden/git-HTTPS clients cannot pass an Access login.
- Notifications: ntfy/webhook + Telegram (user decision 2026-11-19; real bot test by the user later). No other channels planned.
- Home Assistant template: DROPPED (2026-11-16): needs host networking, which Dockwren refuses.
- Multi-user / roles: not wanted (2026-11-14). Single admin stays.
- Server migration: DONE via config export + `dockwren recover` (v0.1.56). Direct `dockwren migrate` DROPPED (2026-11-17), off-host covers it. The cloudflared connector is not managed by Dockwren.
- Off-host on AWS and a public status page: DROPPED (2026-11-21), low value (B2 is tested).
- DB majors NOT bumped (2026-12-15): postgres 16/17 supported to 2028/29 (19 is 1 month old), redis 7.4 to 2029, mariadb 11.8 + mysql 8.4 are LTS; mariadb 13.x/mysql 26.x are short-lived. Existing installs keep their DB (not in `image_pins`). Revisit when an app recommends a newer one or a new LTS appears.
- Radicale (2026-12-16): official image has only the built-in server (upstream: not for production); kept (200 parallel requests ok). Switch when the image ships cheroot/hypercorn.

## Standing
- BEFORE EVERY TAG run `scripts/docs-check.sh` (README versions/apps/CLI/install options/env vars/links, no private IPs or hostnames, GitHub description/topics/license); fix what it flags. Screenshots: regenerate with `~/work/tools/shots_gallery.py` on a demo VPS (memory `pitfalls-dockwren`) into `docs/screenshots/` AND `site/shots/` when the UI changes; Overview only from a VPS with hostname demo-server.
- NEW FEATURE = add its keyword to `scripts/features.txt` in the same release: docs-check then fails until README AND site/index.html mention it (added 2026-11-19 after the site lagged ~12 features).
- At every tag/wrapup with new features re-check README, GitHub description/topics, SECURITY.md, docs/TEMPLATES.md (memory public-repo-freshness).
- Screenshots last reshot 2026-12-19 (16:9 @2x, demo VPS).
- Seafile (v0.1.119, in the panel, NOT installed on this server): to install, DNS-only A record -> Tailscale IP (Cloudflare write: confirm + infra-write marker), Caddy DNS-challenge publish, data on /mnt/backup/seafile via symlink (backups then hold the DB only: ask the user about restic/offsite). Idea: host-folder field with mount check, only if external disks become common.
