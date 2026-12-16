# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- CLI vs panel: nothing coordinates a `dockwren remove` (or other CLI command) with a panel job on the same app. Observed 2026-12-16: `remove` while the panel was applying settings reported success and the job's `up -d` recreated the container. Idea: a per-instance lock file taken by both. (2026-12-16)
- CSP: web terminal page alone keeps `style-src 'unsafe-inline'` (xterm.js injects <style> at runtime); revisit if xterm gets a nonce/CSSOM-only mode. (2026-11-21)
- Hardening left: external independent review; Docker socket proxy (later); optional re-gate of stored third-party templates at load (model_gate async, load_all sync). Roadmap: memory hardening-roadmap. (2026-11-21)
- Watch: `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama, build-time); drop `--ignore` when askama moves off it. Big files if wanted: `install.rs`, `template.rs`. (2026-11-21)
- More catalog templates: 49 in `apps/`; pick a popular app. VPS test notes: memory `pitfalls-vps-templates`. (2026-12-16)
- Security recheck at each release: run `scripts/image-updates.py -v` (pins vs newest tags, flags release notes that mention security). Not covered by it: mariadb 11.8.10 `gosu` is still Go 1.24.6 (fix 1.24.13), nextcloud PHP. Per bump: edit pin + template `version`, `cargo build`, `scripts/bump-test.sh <app> [KEY=VALUE]`, remove pulled images by name. Also `--majors` (DB majors: see Decisions). (2026-12-15)
- UPS (NUT, v0.1.98), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25% (needs upsd admin user), optional panel button, `dockwren setup-ups` untested on fresh/Ubuntu/older NUT; check nut unit names in journalctl. (2026-11-20)
- Adopt containers/Compose (phases 1+2 built, v0.1.80): open: ports claimed in .env, ProtectHome files, restore test/clone for host folders. (2026-11-18)
- Non-code: list Dockwren in awesome-selfhosted + public announcement (outward: ask the user first).
- Passkeys: reauth prompts (Passwords, terminal, updates) still take a typed code; passkeys work only on the hostname they were added on. (2026-11-17)

## Decisions (do not re-propose)
- App e-mail: SMTP is set per app (template fields, collapsed section), no panel-wide SMTP; the password is write-only and stays in the instance `.env`; test = the app's own command (`[mail_test]`), not a connection check from the panel. Live test: `~/work/tools/test_mail_ui.py`. (2026-12-16)
- Freeze prevention DONE (v0.1.113 fix, v0.1.115 watchdog, `scripts/smoke.sh` after every deploy). Clippy `significant_drop_*` lints DROPPED (21 style hits, they miss the original double-lock bug). Existing installs get the watchdog drop-in only via `sudo dockwren self-update` or re-running install.sh.
- File Browser template DROPPED (2026-11-21, upstream archived, no security fixes). Dozzle DROPPED (needs docker.sock). Excalidraw skipped (no version tags; revisit). Forgejo reserves the name admin (default user forgejo-admin).
- Vikunja template: in since v0.1.137 (dropped 2026-11-20 only for the tar-less image; the probed backup helper fixed that).
- Multi-server over SSH: DROPPED by the user (2026-11-15).
- Name stays "Dockwren" (user, 2026-11-13), despite the pending USPTO "DOCKWARE" filing.
- Repo is public (user approved 2026-11-13); ask before any visibility change.
- Cloudflare Access on `expose` is opt-in (`--access`): Bitwarden/git-HTTPS clients cannot pass an Access login.
- Notifications: ntfy/webhook; Telegram ADDED as a third channel by user decision 2026-11-19 (separate section under ntfy, not a dropdown; fake-server test, real bot test by user later; also a 640x640 Telegram profile logo from static/icon-512.png). No other channels planned.
- Home Assistant template: DROPPED (2026-11-16): needs host networking, which Dockwren refuses.
- Multi-user / roles: not wanted (2026-11-14). Single admin stays.
- Server migration: DONE via config export (panel settings included) + `dockwren recover` (v0.1.56, tested on a real VPS 2026-11-17). Direct `dockwren migrate` without an off-host target: DROPPED (2026-11-17), off-host covers the real case. The tunnel connector (cloudflared) is not managed by Dockwren: the user runs it on the new server.
- Off-host on AWS and a public status page: DROPPED (2026-11-21), low value (B2 is tested).
- DB majors NOT bumped (2026-12-15): postgres 16/17 supported to 2028/29 (19 is 1 month old), redis 7.4 to 2029, mariadb 11.8 + mysql 8.4 are LTS; mariadb 13.x/mysql 26.x are short-lived. Existing installs keep their DB (not in `image_pins`). Revisit when an app recommends a newer one or a new LTS appears.
- Radicale (2026-12-16): official image has only the built-in server (upstream: not for production); kept (200 parallel requests ok). Switch when the image ships cheroot/hypercorn.

## Standing
- BEFORE EVERY TAG run `scripts/docs-check.sh` (README versions/apps/CLI/install options/env vars/links, no private IPs or hostnames, GitHub description/topics/license); fix what it flags. Screenshots: regenerate with `tools/shots.py` (the `apps-*-view.png` frames) into `docs/screenshots/` when the UI changes; never use Overview (shows the real hostname).
- NEW FEATURE = add its keyword to `scripts/features.txt` in the same release: docs-check then fails until README AND site/index.html mention it (added 2026-11-19 after the site lagged ~12 features).
- At every tag/wrapup with new features re-check README, GitHub description/topics, SECURITY.md, docs/TEMPLATES.md (memory public-repo-freshness).
- Screenshots last reshot 2026-11-20 (1440x810 @2x).
- Seafile (user wish 2026-11-22): RELEASED in v0.1.119 (live in the panel on this server, NOT installed; apps/seafile, 13.0.30, CE without SeaDoc). Open on the real server: install it (hostname seafile.<domain>, DNS-only A record -> Tailscale IP = Cloudflare write, confirm + infra-write marker; Caddy DNS-challenge publish), stop, move data to /mnt/backup/seafile + symlink `data` (backups then hold DB only: HDD copy = restic/offsite, ask user), clients SER8 + Poco (Tailscale ON). Idea: host-folder field with mount check (disk missing at boot -> Docker would create an empty dir), only if external disks become common. SeaDoc/notification server not included.
