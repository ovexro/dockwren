# Security policy

Dockwren holds access to the Docker socket, which is equivalent to root on the host, so security
reports are taken seriously.

## Reporting a vulnerability

Please do not open a public issue. Use GitHub's private vulnerability reporting on this repository
("Security" tab, "Report a vulnerability"). Include the version, what you did and what happened.
You will get an answer within a few days; fixes ship as a new release with a note in the changelog.

## Supported versions

Only the latest release receives fixes while the project is pre-1.0.

## Hardening notes

See "Security notes" in the README: keep the default loopback bind, put TLS and an identity layer
in front, and never expose the panel on a public port without HTTPS.

There is no Docker socket proxy in front of the panel, on purpose: it would not stop a compromised panel.
The panel has to create and start containers with folders of the server mounted, so a filter on API
paths allows exactly what an attacker would ask for. A proxy that also checks the request bodies can be
bypassed: Docker resolves a mounted path when the container starts, so a folder the panel owns can be
swapped for a link after the check (reproduced on Docker 26.1.5). The protection is keeping others out
of the panel: the loopback bind, an identity layer in front and two-factor sign-in.

The panel itself sends a strict Content-Security-Policy (scripts only from its own origin, no inline
scripts, no framing), `X-Frame-Options: DENY`, `nosniff`, `Referrer-Policy: same-origin` and a restrictive
Permissions-Policy on every response, plus HSTS when it is reached over HTTPS through a proxy or tunnel.
Dependencies are audited with `cargo audit` on every change and weekly.

Sessions last 12 hours and are stored hashed (never the raw cookie). Settings → Security lists the live
sessions with the client address as the proxy reports it (a hint, not proof) and can end all but the
current one; changing the password ends all of them.

The client address is the last entry of `X-Forwarded-For`, the one written by the proxy in front of the
panel, and it is believed only when the connection comes from this machine or a private network, where
such a proxy runs; from any other address the real peer is shown. `Cf-Connecting-Ip` is not used for
it, because a proxy other than Cloudflare passes on whatever the client put there. Your own proxy must
therefore set `X-Forwarded-For` (nginx: `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`);
one that passes the client's header through untouched lets the client choose the address. With a
second proxy or CDN in front of yours, have yours put the real client address last (nginx: the
`real_ip` module), or that outer proxy's address is shown.

Wrong passwords and codes are counted per address (an IPv6 address as its /64) and, from a signed-in
session, per session: 5 in 5 minutes lock that address or session for 60 seconds, each next lock twice as
long, up to an hour. Addresses that have never signed in successfully also share one bucket of 5 per 5
minutes (locks up to 10 minutes), so guessing from many addresses is no faster, while an address that
has signed in before is not held up by strangers. Every attempt is counted before it is checked, so
parallel requests cannot all pass.

A session alone is not enough for what would outlast it. Turning on two-factor sign-in, adding a passkey,
and changing or switching off the off-host backup target ask for the panel password again (plus a code
when two-factor is on), so a stolen session cannot lock the admin out or have later backups, with every
app's passwords, sent elsewhere. The web terminal, OS updates, the panel's self-update, showing an app's
passwords and the config export ask the same.

## Server folders

Some apps are pointed at a folder of the server (music, films, books, files to sync). The panel never
gives an app a system folder (`/etc`, `/root`, `/usr`, Docker's or Dockwren's own data and the like, a
folder that contains one, a hidden folder or a whole home folder), and choosing any folder other than
the suggested one asks for the password. Changing an adopted stack asks for it too, and it cannot gain
a system folder that way. An update of a third-party template cannot add a folder. On the command line
(`dockwren install`) no password is asked and system folders are still refused.

## Updating the panel from Settings

Off until you run `sudo dockwren self-update` once (or install with the current `install.sh`), which
adds a systemd drop-in. The button needs a session, a same-origin request and your password (plus the
2FA code). The panel itself only writes the file `selfupdate.requested` in its data directory and
exits; systemd restarts it and a root-run `ExecStartPre` hook (`dockwren self-update --on-start`)
fetches the newest release **itself** from GitHub over HTTPS and installs it only if the binary matches
the release's `SHA256SUMS`, and only if `SHA256SUMS.sig` is a valid ed25519 signature by the Dockwren release key (public key built into the binary). The panel never supplies a binary or a version to root, so a compromised
panel can at most trigger an update to the newest genuine release. The private key is kept off GitHub
and off the build machines (passphrase-protected); the release workflow only creates a draft, and
`scripts/sign-release.sh` signs and publishes it, so a compromised GitHub account or workflow cannot
publish a binary that installs. Limitations: the key is not rotatable without a new release of the
installer and binary (a lost or leaked key means telling users to reinstall), and a signature does not
bind a version, so self-update refuses anything not newer than the running version, and both it and the installer
run the verified binary with `--version` and refuse it unless it names the release it was published under (an
older signed release replayed under a new tag does not install). A compromised GitHub account can still hold
back a new release, so users stay on an old one. The previous binary is kept as `dockwren.prev`.

## Installing OS updates from the panel

Off by default and needs two separate steps by you: running `sudo dockwren setup-osupdate` on the
server (as root), and turning it on in Settings (password and 2FA code required; flag file
`osupdate.enabled` in the data directory).

The panel stays sandboxed and unprivileged (a systemd unit with no capabilities, no private devices, a syscall allow-list, no kernel tunables or modules, and only the socket families it needs; rated 1.3 by `systemd-analyze security`): it cannot run `apt-get` and gets no sudo or polkit rule.
It can only create the file `osupdate.trigger` in its own data directory. A root-owned systemd path
unit (`dockwren-osupdate.path`) watches for that file and starts `dockwren-osupdate.service`, which
runs a fixed script (`/usr/local/lib/dockwren/osupdate.sh`): `apt-get update`, then
`apt-get full-upgrade` non-interactively, keeping your existing config files. The script ignores
the content of the trigger, so the only thing a compromised panel process could do with this feature
is start a package update. It never reboots. The log is written by root to
`/var/log/dockwren-osupdate.log` and only read by the panel.

- Each start needs the session cookie, a same-origin request and the password (plus the 2FA code when on).
- One run at a time; a second start while one runs is refused.
- Every start is written to the panel log and raises a `host.os_update_run` notification; a failed or
  interrupted run raises `job.failed`.
- `full-upgrade` can install new packages (for example a new kernel) and remove obsolete ones, which
  is what Debian recommends for routine updates; a plain `upgrade` would leave kernel updates behind.
- To remove it: `systemctl disable --now dockwren-osupdate.path`, then delete the two unit files in
  `/etc/systemd/system/` and `/usr/local/lib/dockwren/`.

## UPS (NUT)

If NUT's `upsd` answers on `127.0.0.1:3493` (or the address in `DOCKWREN_NUT`), the unprivileged
panel connects every 10 seconds and sends only `LIST UPS`, `LIST VAR <ups>` and `LOGOUT`: read-only,
no credentials, nothing is changed and the server is never shut down by Dockwren (that stays with
NUT's `upsmon`). `sudo dockwren setup-ups` is the only privileged part and runs only when you start it
in a terminal: it runs `apt-get install nut-client nut-server` and `nut-scanner -U`, writes
`/etc/nut/{nut,ups,upsd.users,upsmon}.conf` (mode 0640, root:nut, with a random internal password that
never leaves the server) and restarts the NUT services; it refuses to change an existing NUT setup. Keep `upsd` on loopback (its default); `DOCKWREN_NUT=off` switches the reader off.

## Disk health (SMART)

Optional: running `sudo dockwren setup-smart` once installs `dockwren-smart.timer` and
`dockwren-smart.service`. The service runs as root, hardened (`ProtectSystem=strict`, `ProtectHome`,
`NoNewPrivileges`, `PrivateTmp`, write access only to the data folder), and runs the fixed command
`dockwren smart-collect --data-dir <data dir>` once an hour. That executes only `smartctl` (read-only
queries; never a self-test or a setting change) and writes `smart.json` with model, health verdict,
temperature, power-on hours and error counters (no serial numbers), owned by the panel user. The panel
gets no device access and no new privilege; it only reads the file, and a compromised panel can
at worst write a false `smart.json` that nothing privileged reads.
- To remove it: `systemctl disable --now dockwren-smart.timer`, delete the two unit files in
  `/etc/systemd/system/`, and delete `smart.json` from the data folder.

## Web terminal

Off by default. It is turned on either in Settings (password and 2FA code required; stored as a flag file `terminal.enabled` in the data directory, and the change is logged and raises a notification) or forced on with `DOCKWREN_TERMINAL=1`. While off, every terminal route answers 404. Turning it off does not close sessions already open. When on, a logged-in admin
can open a shell (bash, else sh, as the container's default user) inside a container of an app
Dockwren installed (Compose project `dockwren-<name>`). It is never a shell on the host, and other
containers are refused.

Threat model: anyone who controls the panel session could already control Docker, but the terminal
makes that one click, so it is guarded:

- Needs the session cookie, and the WebSocket upgrade must carry an `Origin` equal to the panel's host
  (a missing or foreign `Origin` is refused).
- Each open needs the password again (plus the 2FA code when 2FA is on); the grant lasts 10 minutes and
  is tied to that session. Wrong guesses are counted against that session alone (5 per 5 minutes, then locks of 1, 2, 4 ... minutes up to an hour), so a stolen session cannot guess its way into other sign-ins and cannot lock the admin out.
- Requests that arrive through a Cloudflare Tunnel (`Cf-Connecting-Ip` present) are refused unless 2FA is on.
  This header is set by Cloudflare; if you run your own proxy that is not Cloudflare, it is not detected,
  so keep 2FA on there too.
- At most 3 terminals at once, closed after 30 minutes without typing or 4 hours in total; messages over 64 KiB are dropped.
- Every open and close is written to the panel log (container, short session hash, duration, reason) and
  raises a `terminal.opened` notification (bell, ntfy, webhook). Keystrokes and output are not recorded.
- On close the panel sends Ctrl-C and `exit` and closes stdin. Docker cannot kill an exec directly, so a
  process that ignores this can outlive the session.
- xterm.js is third-party JavaScript served from the panel's own origin; versions and checksums are in
  `static/README.md`. A small patch (`scripts/vendor-xterm.py`) lets it run under the same strict Content
  Security Policy as every other page, without inline styles.

## Config export files

`dockwren export FILE` writes every app's configuration, including the passwords in each app's `.env`,
into one file. It is encrypted with a passphrase you choose (at least 12 characters; ChaCha20-Poly1305,
key derived with Argon2id) and created with mode 0600. It is CLI only on purpose: there is no download
button in the web UI. Treat the file like a password manager export, and do not leave the passphrase
in shell history (use `DOCKWREN_PASSPHRASE` from a protected environment, or type it on stdin). The file
does not contain app data, the admin password or the off-host backup credentials.

With off-host backups on, the same kind of export (same format, no app data) is also uploaded after every
backup as a restic snapshot tagged `config`. It is sealed with the repository password and then encrypted
again by restic, so whoever holds the repository password can read your apps' passwords: protect that
password like the export passphrase. `dockwren recover` uses it to rebuild a lost server.

The restore test (`dockwren restore-test`, or weekly when switched on) starts a short-lived copy of an app from its newest snapshot. The copy has the same configuration and secrets as the app, its ports are bound to this server only, and it is deleted when the test ends (folder `restore-test/` in the data directory).

## Third-party templates

Templates from a git URL are pinned to one full commit hash, fetched without hooks, submodules or a checkout (only `manifest.toml`, `compose.yaml` and `icon.svg` are read), and shown for approval before they are stored. The same checks run from Settings and from the command line, on the text and on the file as Docker Compose resolves it. A stored copy that was edited, or that passed older rules, is checked again at the next start and left out of the catalog if it fails. They may not run commands in containers, reuse a built-in id, or use devices, extra privileges or long-form mounts. The checks are not a sandbox: an approved app still runs whatever its container images do, so only add sources you have read. Backups and restores run `tar` from the app's own image as root in a container without network that sees only the app's data folders, never its Compose file, and with every Linux capability dropped except those needed to read and write files and keep their owner and mode (so a crafted archive cannot create a device node). For a host folder of an adopted stack it sees that folder alone, never its parent.
