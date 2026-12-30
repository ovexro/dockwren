<p align="center">
  <img src="static/icon-192.png" alt="Dockwren" width="72">
</p>

<h1 align="center">Dockwren</h1>

<p align="center">
  <strong>A small, Docker-only control panel for your own server.</strong><br>
  Install apps from Compose templates, update them with automatic rollback, back up and restore them,<br>
  publish them over HTTPS and keep an eye on the host. One static Rust binary, no database, no agents.
</p>

<p align="center">
  <a href="https://github.com/ovexro/dockwren/releases"><img src="https://img.shields.io/github/v/release/ovexro/dockwren" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache_2.0-blue.svg" alt="License: Apache 2.0"></a>
  <a href="https://dockwren.dev">Website</a> &bull;
  <a href="docs/FEATURES.md">Features</a> &bull;
  <a href="docs/OPERATIONS.md">Operations</a> &bull;
  <a href="SECURITY.md">Security</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/overview-dark.png">
    <img src="docs/screenshots/overview-light.png" alt="Dockwren Overview: server details, live tiles and the running containers sorted by CPU" width="100%">
  </picture>
</p>

## Quick start

On a fresh Debian or Ubuntu server, as root (installs Docker if it is missing):

```sh
curl -fsSL https://raw.githubusercontent.com/ovexro/dockwren/main/install.sh | sudo bash
```

It downloads the latest release binary for your architecture (x86_64 or aarch64), creates a
`dockwren` system user and a systemd service, and prints the admin password **once**. The panel
listens on `127.0.0.1:8080` only; reach it with an SSH tunnel:

```sh
ssh -L 8080:127.0.0.1:8080 you@your-server
```

then open `http://localhost:8080`. Read the script before piping it to a shell; options are
described at its top (for example `--binary` to use a binary you copied yourself). Release
binaries and `SHA256SUMS` are on the [releases page](https://github.com/ovexro/dockwren/releases).
Every release is a signed release: `SHA256SUMS` carries an ed25519 signature (`SHA256SUMS.sig`) made with
a key that is kept off GitHub and off the build machines. The installer (needs `openssl`) and
`dockwren self-update` check that signature, then the binary against `SHA256SUMS`, and stop on a mismatch.
Each
binary also carries a signed build attestation; to check where it was built, run
`gh attestation verify dockwren-x86_64-linux --repo ovexro/dockwren`.

## Why Dockwren

Dockwren does not try to list the most apps. It tries to be the panel you can leave running on a home server without worrying.

- **Backups you can trust.** Snapshots are verified, and a weekly test restore proves that one really comes back. Off-host copies are encrypted.
- **Closed by default.** The panel listens on localhost and apps bind to `127.0.0.1`. Reaching them from outside is your choice: a built-in Cloudflare Tunnel (with DNS handling and optional Cloudflare Access) or direct HTTPS.
- **Tested on real servers.** Every bundled template is installed on a real server before it ships, and the code has almost 400 automated tests, including fuzzing of everything that reads untrusted input: templates, pasted Compose files and config imports.
- **Careful about itself.** The panel runs as a tightly sandboxed systemd service (rated OK by `systemd-analyze security`), the installer and self-update check an offline-key signature and the release checksums, release binaries carry signed build attestations, and CI audits dependencies and licenses. A systemd watchdog restarts the panel if it ever stops answering its own `/health`.
- **Small and calm.** One static binary, no database, no agents, and each page has one job.

## What you get

- **Apps from templates:** Actual Budget, AdGuard Home, Audiobookshelf, Beszel, BookStack, changedetection.io, Dashy, Docmost, Etherpad, Firefly III, Forgejo, FreshRSS, Ghost, Gitea, Gotify, Grafana, Healthchecks, Homarr, Homebox, Homepage, Immich, Jellyfin, Joplin Server, Karakeep, Kavita, Kimai, Linkding, Linkwarden, Listmonk, LubeLogger, Mealie, Memos, Metabase, Miniflux, n8n, Navidrome, Nextcloud, NocoDB, ntfy, Open WebUI, Paperless-AI, Paperless-ngx, Pi-hole, Planka, PrivateBin, Radicale, Readeck, Roundcube, Seafile, SilverBullet, SnappyMail, Stirling-PDF, Syncthing, Tandoor Recipes, Trilium Notes, Umami, Uptime Kuma, Vaultwarden, Vikunja, Wallabag, Wallos, Wiki.js, WordPress. Add your own with a manifest and a Compose file, or paste a Compose file and **edit stack** later, with **version history**. **Adopt** a Compose project that is already running, without touching it.
- **Safe updates:** a snapshot first, a preview of what changes, automatic rollback if the new version is not healthy. Drift detection shows apps that no longer match their files, with one **Apply**.
- **Backups and restore:** scheduled snapshots, **off-host** copies (SFTP or S3, encrypted), verify, weekly test restores, duplicate an app from a snapshot, and `dockwren recover` for a lost server.
- **Public addresses:** Cloudflare Tunnel, or direct HTTPS with Let's Encrypt (bundled Caddy). The panel finds where your domain's DNS is managed and shows the steps for that case. See [Publishing](docs/PUBLISHING.md).
- **Monitoring:** an Overview with live tiles and a sortable table of running containers (with a filter box, also on the installed apps), the date and time at the top and, if you add a city, its **weather on Overview** (Open-Meteo, off until you set it), a Resources page (CPU, load, memory, swap, disk activity, network, temperature, a bar per CPU thread, the busiest containers, point at a chart for the exact time and value), disk, memory and CPU alerts, UPS power-cut alerts (via NUT), crash and health alerts, image vulnerability scan with a full report per app, public address checks. Your own host backup job is watched too: you hear when it fails and, if you switch it on, a **backup summary** after each good run. Notifications go to the panel bell, ntfy, Telegram or a webhook; what cannot be sent while the internet is down is delivered afterwards.
- **Careful by design:** Argon2id login, strict **security headers** (CSP without inline scripts, no framing), **two-factor** and **passkey** sign-in (a passkey also confirms sensitive actions, with your password), **recovery codes** you can renew, a list of signed-in browsers with **sign out everywhere**, an audit log, the **password again** before anything that outlasts a session or hands an app a folder of the server, an opt-in web terminal, **registry login** for private images, **schedule** stop/start, **needs** between apps, resource limits, log caps.

Every feature in detail: [docs/FEATURES.md](docs/FEATURES.md).

## Screenshots

Light and dark follow your GitHub theme. Click an image for full size.

<details open>
<summary><strong>Apps</strong> — health, last backup and one-click actions for every installed app</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/installed-dark.png">
  <img src="docs/screenshots/installed-light.png" alt="Dockwren Apps page: every installed app with health, last backup and one-click actions" width="100%">
</picture>
</details>

<details>
<summary><strong>App catalog</strong> and install forms with generated passwords</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/apps-dark.png">
  <img src="docs/screenshots/apps-light.png" alt="App catalog with search, category chips, icons and an Install button for each app" width="100%">
</picture>
</details>

<details>
<summary><strong>Resources</strong> — CPU, load, memory, disk, network and container charts</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/resources-dark.png">
  <img src="docs/screenshots/resources-light.png" alt="Resources page with CPU, memory, network and disk graphs" width="100%">
</picture>
</details>

<details>
<summary><strong>Backups</strong> — schedule, off-host copies, config export</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-backups-dark.png">
  <img src="docs/screenshots/settings-backups-light.png" alt="Settings, Backups tab: scheduled snapshots and test restores" width="100%">
</picture>
</details>

<details>
<summary><strong>Restore</strong> — verify a snapshot, test it on a copy, or duplicate it as a new app</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/restore-dark.png">
  <img src="docs/screenshots/restore-light.png" alt="Restore page with snapshot list, verify, test restore and duplicate" width="100%">
</picture>
</details>

<details>
<summary><strong>Edit stack</strong> — checked, backed up first, rolled back if it does not come back healthy</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/stack-edit-dark.png">
  <img src="docs/screenshots/stack-edit-light.png" alt="Edit stack form with Compose file and environment" width="100%">
</picture>
</details>

<details>
<summary><strong>Security</strong> and <strong>Notifications</strong> settings</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-security-dark.png">
  <img src="docs/screenshots/settings-security-light.png" alt="Settings, Security tab: two-factor, passkeys, web terminal" width="100%">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-notifications-dark.png">
  <img src="docs/screenshots/settings-notifications-light.png" alt="Settings, Notifications tab: what to be told about, then where it goes" width="100%">
</picture>
</details>

## Status and requirements

Early (v0.1.x): it works and is tested on Debian 13 and Ubuntu 24.04 (x86_64) and on a Raspberry Pi 5
(aarch64), but expect rough edges. Needs Linux with Docker running. To build from source (Rust stable):
`cargo build --release`, then `DOCKWREN_DATA=./data ./target/release/dockwren`.

## Documentation

| | |
| --- | --- |
| [Features](docs/FEATURES.md) | everything Dockwren does, in detail |
| [Operations](docs/OPERATIONS.md) | configuration (`DOCKWREN_*` variables), password, systemd service, per-app notes, security notes |
| [Publishing](docs/PUBLISHING.md) | direct HTTPS with Let's Encrypt, Cloudflare Tunnel |
| [Stacks](docs/STACKS.md) | the Compose allow-list for pasted and adopted stacks |
| [Templates](docs/TEMPLATES.md) | write your own app template |
| [Notifications](docs/NOTIFICATIONS.md) | what raises one, and ntfy, Telegram and webhook forwarding |

CLI: `dockwren [serve | set-password | disable-2fa | status-token [--revoke] | setup-osupdate | setup-smart | setup-ups | self-update | install | export | import | recover | backup [pull] | update | restore | verify | restore-test | scan | doctor | template add/list/remove | cleanup | expose | unexpose | remove]`.

## Support

Dockwren is free and open source. If it saves you time, you can support its development via
[PayPal](https://www.paypal.com/paypalme/ovexro).

## License

Apache-2.0, see [LICENSE](LICENSE). Security reports: see [SECURITY.md](SECURITY.md).
