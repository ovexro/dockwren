# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- Internal security audit, passes 1-6 done 2026-12-20 on Sonnet 5.5 (user: Sonnet only, not Opus; keep going until nothing is left). v0.1.153 shipped passes 1-3. Fixed since, shipped in v0.1.154 (signed, deployed on this server 2026-12-20): a signed OLD release replayed under a new tag (fb161a7); no lockout on turning 2FA off / removing a passkey, and failures counted after the slow check (24a2e5a); root helper containers had MKNOD, so a crafted `files.tar.gz` planted a world-writable device node in a data folder (5ba489a, `HELPER_LIMITS`, real-Docker test `a_hostile_archive_plants_no_device_and_leaves_its_folder_alone`); proxy address headers believed from any peer, so a direct client could dodge the new-address alert (1169e78). Then, after the release: the sign-in limit is now per address / per session with doubling locks and a shared bucket for never-seen addresses (src/auth/limiter.rs), and a stray `refund_attempt` in passkey `register` (my 24a2e5a) that gave free guesses to a session was removed (shipped in v0.1.155, signed, deployed here; end-to-end test `~/work/tools/test_signin_limit.py`). Read with no finding: terminal, deliver, install.rs env quoting, every reauth call site, thirdparty, upstream, public.rs/public_ui (only the token charset, 1169e78). Pass 7 (2026-12-20): read webcheck, notify (list/dismiss/escaping), docker.rs ids, restoretest: one finding, an app named `rt-<x>` shared its Compose project with the restore-test copy of `<x>` (its `down -v` could remove the real app's containers; same for an app named `caddy` and the Direct HTTPS proxy): names `rt-*` and `caddy` are now reserved for NEW apps and the restore test skips on a collision (v0.1.156). Open: immich image recheck (ghcr 429), template.rs only through proptests, an outside review. (2026-12-20)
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
- NEXT: pass 7 on Sonnet over what no audit read yet (webcheck.rs, notify.rs senders, docker.rs, restoretest.rs beyond its rm). (2026-12-20)
