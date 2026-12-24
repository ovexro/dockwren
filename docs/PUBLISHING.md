# Publishing apps (HTTPS)

How to give an app a public address: directly with Let's Encrypt, or through a Cloudflare Tunnel.

## The Public URL dialog

Save a hostname and Dockwren looks up where the domain's DNS is managed (it asks the domain's own name
servers, so a record you just added is seen at once) and shows the steps for that case only. The `?`
beside each choice explains it.

| Your DNS | Through Cloudflare Tunnel | Directly to this server |
|---|---|---|
| Cloudflare, token connected | one button, records created for you | one button; the A record is created for you |
| Cloudflare, no token | connect the token first | add the A record shown |
| Namecheap, GoDaddy, any other | move the name servers to Cloudflare first (free; the domain stays where you bought it) | add the A record shown |

A status block says whether the address is **Online** (DNS record, certificate, the app answering) and
checks again by itself every 15 seconds for about ten minutes. Every change is checked first: when
something is in the way (another record on the name, a busy port) nothing is changed. A hostname uses one
method at a time; publishing with the other one switches it over.

Changing or clearing a published hostname takes the old one offline first: direct HTTPS is turned off, or
the tunnel route is removed together with its DNS record and its Access login. A route that leads somewhere
else than this app is left alone, with its records. If Cloudflare cannot be asked, the old name is kept and
you can try again (disconnect Cloudflare to change it without cleaning up there). `dockwren expose
<instance> <new-hostname> --yes` does the same; `dockwren unexpose <instance> --yes` only removes.

With a server behind a provider that shares addresses (CGNAT) and DNS outside Cloudflare, the app cannot
be opened from the internet: move the name servers to Cloudflare and use the tunnel.

## Direct HTTPS (Caddy, no Cloudflare Tunnel)

Dockwren starts one Caddy container (`dockwren-caddy`, host networking) that listens on ports 80 and 443,
requests a free Let's Encrypt certificate (HTTP-01) and proxies the hostname to the app. Requirements: an
A record for the hostname pointing at this server's public IP (DNS only, not proxied), and ports 80/443
free on the server and forwarded to it. The Check button tests these and changes nothing. Certificates are
kept in `caddy/data` in the data directory. If `ufw` is active, Check shows the exact `ufw allow` commands
(the panel never changes your firewall). The dialog shows when the certificate expires; Caddy renews it by
itself. The config export keeps which apps are direct, and the panel restarts Caddy on start, so a
restored server re-issues certificates without extra steps (point the records at the new address).

One record named `*` (a wildcard) points every name of a domain at the server, so further apps need no new
record.

With a connected Cloudflare token Dockwren writes the A record itself (DNS only) and removes it again when
you turn direct HTTPS off. TXT, MX and other records on the name are left alone. An address record it did
not make is replaced only after you press Replace.

### DNS challenge and private addresses

You can point the name at this server's LAN or Tailscale address, so only your own devices reach the app
and it still has a real certificate. Caddy then proves the domain with a TXT record in your Cloudflare
account instead of answering on port 80 (token with Zone / DNS / Edit and Zone / Zone / Read; no tunnel right is needed). Tick "My provider blocks port 80"
to use the same proof with the public address. The first time, Dockwren builds a Caddy image that includes
the Cloudflare DNS plugin; this takes a few minutes. While such a name is published the token is also kept in `caddy/cloudflare.env` (mode
0600) in the data directory.

### Two settings for unusual networks

Set in the panel's environment only when needed: `DOCKWREN_PUBLIC_IP` when visitors reach the server on a
different address than the one it connects from, and `DOCKWREN_DNS=ip:port` when the server may not ask
public DNS servers directly. To find the DNS provider the server asks `1.1.1.1` and the domain's name
servers; to find its public address it asks `api.ipify.org`.

## Public hostnames (Cloudflare Tunnel)

With a token pasted in Settings → Cloudflare in the panel, **Publish** creates the tunnel route and the proxied
DNS record. The same from the command line:

```
CLOUDFLARE_API_TOKEN=... CLOUDFLARE_ACCOUNT_ID=... DOCKWREN_TUNNEL_ID=... \
  dockwren expose <instance> [hostname]          # preview only
  dockwren expose <instance> [hostname] --yes    # apply
  dockwren expose <instance> [hostname] --access you@example.com --yes
  dockwren expose <instance> [hostname] --replace-dns --yes   # delete other DNS records under that name first
                                                 # also put a Cloudflare Access login in front
```

Create the token in the Cloudflare dashboard (My Profile, API Tokens, Create Token, Custom token) with
Account / Cloudflare Tunnel / Edit, Zone / DNS / Edit and Zone / Zone / Read, limited to your account and
the one zone (add Account / Access: Apps and Policies / Edit only for `--access`). The Account ID is on
any zone's Overview page; the Tunnel ID is under Zero Trust, Networks, Tunnels (a remotely managed tunnel).
The same steps are on Settings → Cloudflare in the panel. Existing routes and DNS records are never overwritten
without `--replace-dns` (the Replace button). Do not put Cloudflare Access in front of
apps used by mobile or desktop clients.

**One-step install and publish (opt-in).** Apps with an address setting (WordPress, Paperless-ngx,
Gitea, Vaultwarden, Miniflux) have an optional "Public hostname" field on the install form (CLI:
`PUBLIC_HOST=blog.example.com`). It sets the app's address to `https://<hostname>` and records the
hostname. If the three variables above are also in the panel's own environment (for example via a
systemd `EnvironmentFile` with mode 0600), the panel publishes it right after the install. By
default they are not set, the panel holds no Cloudflare credentials, and you publish with
`dockwren expose`. Enabling the variables gives anyone who can log in to the panel the power to edit
that tunnel and those DNS records, so use a token scoped to the one zone.

