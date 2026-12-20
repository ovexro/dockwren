# Backlog

Open items only, one line each, with the date it was last verified open. Delivered work lives in `git log`
(delete the line in the SAME commit that delivers it; grep this file for the feature's keywords first).

## Open
- Internal security audit (user: Sonnet only, keep going until nothing is left). Passes 1-8 done 2026-12-20; what each fixed is in `git log` (v0.1.153 to v0.1.157). Pass 8 read stack.rs, adopt.rs, apps/jobs.rs, update.rs, osupdate.rs, ups.rs, upssetup.rs, apps/stacks.rs: a pasted stack could mount another app's volume or join its network via `name:`; the panel's own environment (`${DOCKWREN_DATA:-./data}`) and `COMPOSE_FILE` in the app's `.env` made the real run differ from the checked model (now `runner::docker_command` + explicit `-f`); the NUT reader had no line/time cap. Passes 9-10 (v0.1.158): limits.rs panicked on a memory value ending in a multi-byte character; the root SMART collector followed a symlink planted at its temp file in the panel's folder (now O_EXCL + fchown); a pasted stack's image may no longer start with a dash. Read clean: clone, needs, power, orphans, registry, hostupdates, verify, drift, diskusage, schedule, listeners, volumes. Clean earlier: terminal, deliver, install.rs, thirdparty, upstream, public.rs, webcheck, notify, docker.rs. template.rs read by hand too (2026-12-20): the line lint is spellable-around, but third-party files also pass `strict_compose` + `model_gate`, bundled and local ones are trusted. Open: an outside review. (2026-12-20)
- xterm.js is a patched 5.5.0 (`scripts/vendor-xterm.py`, strict CSP): drop the patch when upstream ships its own fix (xtermjs/xterm.js issue 4445, PR 6417). (2026-12-20)
- Hardening left: external independent review; Docker socket proxy (later). (2026-11-21)
- Watch: `audit.yml` ignores RUSTSEC-2026-0374 (basic-toml via askama, build-time); drop `--ignore` when askama moves off it. Big files: `install.rs`, `template.rs`. (2026-11-21)
- More catalog templates: 55 in `apps/`; pick another popular app. Ruled out: Calibre-Web, Hedgedoc. VPS test notes: memory `pitfalls-vps-templates`. (2026-12-16)
- Security recheck at each release: `scripts/image-updates.py -v`; ghcr sometimes answers 429 for immich in a full run: check it alone (`image-updates.py --majors immich`). Not covered: mariadb `gosu` (Go 1.24.6), nextcloud PHP. Per bump: pin + template `version`, `scripts/bump-test.sh <app> [KEY=VALUE]` (vikunja needs ADMIN_EMAIL), remove pulled images by name. (2026-12-20)
- UPS (NUT, v0.1.98), user postponed, do not push: `upsmon -c fsd` shutdown test, `battery.charge.low` 25%, untested `dockwren setup-ups` on fresh/Ubuntu/older NUT. (2026-11-20)
- Adopt containers/Compose (v0.1.80): open: ports claimed in .env, ProtectHome files, restore test/clone for host folders. (2026-11-18)
- Non-code: awesome-selfhosted listing is NOT possible before 2027-03-13 (first release v0.1.0 was 2026-11-13; their rule: first release more than 4 months old). Their CONTRIBUTING forbids an agent to write the entry or open the PR: the USER writes `software/dockwren.yml` (template `.github/ISSUE_TEMPLATE/addition.md` in awesome-selfhosted-data) and submits it; I may only review it and check the criteria. Fit: tag `Self-hosting Solutions` (Cosmos and Cloudron are listed there); risk: their "generic container tool belongs to awesome-sysadmin" rule. Public announcement: outward, ask the user first. (2026-12-20)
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
- NEXT: every source file is now read (pass 12: template.rs, nothing). Nothing left for the internal audit: wait for an outside review. (2026-12-20)
- Immich v4 (v4.0.0 released 2026-12-18; migration guide immich.app/blog/v4-migration). PLAN. Step A DONE and tested 2026-12-20 (user chose it before a patch release; v4.0.0 itself, not yet released as a Dockwren version): `bump-test.sh immich` v3.4.3 to v4.0.0 OK with the pre-update dump, http 200 before and after, check.sh green. Not tested: a real library, the app's own login, the pg19 step. Ships with the next release. Original plan: (2) template v4, step A: server + machine-learning to v4.x, add `./cache:/cache` to immich-server, KEEP postgres 14 (the guide calls pg19 optional; `pinned_major` already blocks a silent 14-to-19 jump in updates; `MACHINE_LEARNING_MODEL_REVISION: v2` is already set); (3) test on a throwaway OVH VPS: install v3 with real data, run the panel update to v4, backup + restore-test, `bump-test.sh immich`; (4) step B, pg19 (`19-vectorchord1.5.0-upgrade` image) only as a separate, explicit migration: the guide does not say how the `-upgrade` image treats an existing `./db` folder, rollback, or duration, so test it on a copy with a dump taken first; new installs may start on pg19 once proven. DECISION for the user: go with A first? Also in v4: Helmet defaults on (custom map styles), v2 mobile apps unsupported, FUTO Backups becomes paid ~Jan 2027 (not needed by us). (2026-12-20)
