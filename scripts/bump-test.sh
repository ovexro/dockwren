#!/usr/bin/env bash
# Template bump test: install a catalog app with the OLD binary (the installed one), then `dockwren update` it with the
# NEW binary (target/debug/dockwren, which embeds the edited templates) and check it comes back healthy on the new image.
#   scripts/bump-test.sh <app> [KEY=VALUE...]      e.g. scripts/bump-test.sh navidrome MUSIC_PATH=/tmp/x
# A template that asks for ADMIN_EMAIL or SITE_OWNER gets admin@example.org unless one is passed.
# Env: OLD_BIN (default /usr/local/bin/dockwren), NEW_BIN (default target/debug/dockwren, build it first),
#      KEEP=1 leaves the test instance running (remove it later with `dockwren remove dockwren-test-<app>`).
# Everything lives in its own DOCKWREN_DATA (a new dir under target/, left behind and printed as a LEFTOVER line at the end: remove it by that literal path, with sudo if it holds a database folder) and
# the instance is named dockwren-test-<app>, so it never touches the real panel. Pulls the real images (needs network).
# Prints one RESULT line; exit 1 if the instance is not healthy before or after the update or the image did not change.
set -euo pipefail
cd "$(dirname "$0")/.."
app=${1:?usage: bump-test.sh <app> [KEY=VALUE...]}
shift
old=${OLD_BIN:-/usr/local/bin/dockwren}
new=${NEW_BIN:-target/debug/dockwren}
inst="dockwren-test-$app"
export DOCKWREN_DATA
DOCKWREN_DATA=$(mktemp -d -p "$PWD/target" dockwren-test-bump-XXXXXX)  # under target/ (git-ignored, inside the work safe zone)
log() { printf '[%s] %s\n' "$app" "$*"; }
fail() { printf 'RESULT %s: FAIL %s\n' "$app" "$*"; exit 1; }

images() { docker ps --filter "name=dockwren-$inst-" --format '{{.Image}}' | sort | tr '\n' ' '; }
port() { sed -nE "s/^WEB_PORT='?([0-9]+)'?$/\1/p" "$DOCKWREN_DATA/instances/$inst/.env" | head -1; }  # the app's own WEB_PORT (docker ps lists e.g. gitea's SSH port first)
http() { curl -s -o /dev/null -m 20 -w '%{http_code}' "http://127.0.0.1:$(port)/" || true; }

log "install with $("$old" --version)"
# A fixed high port: the test panel's "auto" only sees ports that listen right now, so it once took the port of a real app
# that was mid-restart (2026-12-15, wordpress update failed "port is already allocated"). Pass WEB_PORT=... to override.
case " $* " in *" WEB_PORT="*) ;; *) set -- "WEB_PORT=$((18000 + RANDOM % 2000))" "$@" ;; esac
# Same for SSH_PORT (gitea, forgejo): two tests started together both took 8103 (2026-12-18, gitea "port is already allocated").
if grep -q 'key = "SSH_PORT"' "apps/$app/manifest.toml"; then
  case " $* " in *" SSH_PORT="*) ;; *) set -- "SSH_PORT=$((20000 + RANDOM % 2000))" "$@" ;; esac
fi
# A required e-mail field has no default, so the install would stop at "Admin e-mail: required".
for key in ADMIN_EMAIL SITE_OWNER; do
  if grep -q "key = \"$key\"" "apps/$app/manifest.toml"; then
    case " $* " in *" $key="*) ;; *) set -- "$key=admin@example.org" "$@" ;; esac
  fi
done
timeout 900 "$old" install "$app" "INSTANCE_NAME=$inst" "$@" 2>&1 | sed -E 's/(\(shown once\):).*/\1 (hidden)/' | tail -12
img_before=$(images)
[ -n "$img_before" ] || fail "no container after the old install"
code_before=$(http)
[ "$code_before" != 000 ] || fail "web port $(port) does not answer HTTP before the update"
log "old images: $img_before | http $code_before"

log "update with $("$new" --version)"
timeout 900 "$new" update "$inst" 2>&1 | tail -12
img_after=$(images)
code_after=$(http)
log "new images: $img_after | http $code_after"

unhealthy=$(docker ps --filter "name=dockwren-$inst-" --filter health=unhealthy --format '{{.Names}}')
[ -z "$unhealthy" ] || fail "unhealthy after update: $unhealthy"
[ "$img_before" != "$img_after" ] || fail "image set did not change"
[ "$code_after" != 000 ] || fail "web port does not answer HTTP after the update"
[ "$code_after" = "$code_before" ] || fail "http answer changed: $code_before -> $code_after"

if [ "${KEEP:-0}" != 1 ]; then "$new" remove "$inst" | tail -1; fi
# The test folder is NOT deleted here (a deletion target must be a literal path, never a variable). Containers such as
# postgres leave files owned by their own user, so `rm` without sudo fails on them (immich, 2026-12-20): print the exact command.
printf 'LEFTOVER %s: remove it by this literal path when done (sudo is needed if the app has a database folder):\n  sudo -n rm -rf %s\n' "$app" "$DOCKWREN_DATA"
printf 'RESULT %s: OK (http %s -> %s)\n' "$app" "$code_before" "$code_after"
