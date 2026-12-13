#!/bin/sh
# Moves Home Assistant, Piper and Parakeet from Avrana to the smart-home box.
# Run on Avrana as cody. <box> is an ssh host Avrana reaches without a password.
#
#   sh move-ha.sh <box> check      checks everything; changes nothing
#   sh move-ha.sh <box> prep       any day before: copies the big folders, pulls the
#                                  images and builds Parakeet there. Nothing stops here.
#   sh move-ha.sh <box> go         move day. Voice is down for about 10 minutes.
#   sh move-ha.sh <box> rollback   stops the box's copy and starts Avrana's again.
#
# Only one Home Assistant may run at a time, or both fight over the puck. "go"
# stops Avrana's before starting the box's; "rollback" does the reverse.
# Avrana's folder is never changed, so rollback always has it to go back to.
# See docs/smart-home-box-migration.md.
set -eu

SRC="$HOME/avrana/services/home-assistant"
DST="smart-home"                         # ~/smart-home on the box
SERVICES="home-assistant wyoming-piper parakeet"
NETBOX="netbox"                          # holds the backup webhook URL
HOOK="kitchen/backups/.ha-webhook"
AVRANA_IP="10.0.0.218"
PUCK="assist_satellite.home_assistant_voice_0992d5_assist_satellite"
HELPER="alpine:3.20"                     # reads and writes the root-owned HA files

say() { printf '%s\n' "$*"; }
die() { printf 'Stopped: %s\n' "$*" >&2; exit 1; }
on() { ssh -o BatchMode=yes -o ConnectTimeout=10 "$BOX" "$@"; }

# Tar of paths under $SRC, read as root inside a throwaway container. Missing paths are skipped.
pack() {
  docker run --rm -v "$SRC:/src:ro" "$HELPER" sh -c \
    'cd /src || exit 1; keep=""; for p in "$@"; do if [ -e "$p" ]; then keep="$keep $p"; fi; done; tar czf - $keep' -- "$@"
}
# Unpack that tar into ~/smart-home on the box, keeping owners.
unpack() {
  on "mkdir -p \$HOME/$DST && docker run --rm -i -v \$HOME/$DST:/dst $HELPER tar xzf - -C /dst"
}

images() { grep -o 'image: [^ ]*@sha256:[0-9a-f]*' "$SRC/docker-compose.yml" | cut -d' ' -f2 | grep -v speech-to-phrase; }

token_header() { # "Authorization: Bearer ..." from .env, never echoed
  printf 'Authorization: Bearer %s\n' "$(grep -h '^HASS_TOKEN=' "$SRC/.env" | cut -d= -f2-)"
}

ha_code() { on "curl -s -o /dev/null -w '%{http_code}' -m 5 http://127.0.0.1:8123/manifest.json" 2>/dev/null || true; }

preflight() {
  say "Checking..."
  [ -f "$SRC/docker-compose.yml" ] || die "no $SRC/docker-compose.yml"
  on true || die "can't ssh to $BOX without a password"
  on "docker info >/dev/null 2>&1" || die "docker isn't usable for $(on whoami) on $BOX (run prepare-box.sh, then log in again)"
  on "command -v curl >/dev/null" || die "curl missing on $BOX"
  ssh -o BatchMode=yes -o ConnectTimeout=10 "$NETBOX" true || die "can't ssh to $NETBOX"
  docker image inspect "$HELPER" >/dev/null 2>&1 || docker pull -q "$HELPER" >/dev/null
  free=$(on "df -Pk \$HOME | awk 'NR==2 {print \$4}'")
  [ "$free" -gt 3000000 ] || die "less than 3 GB free on $BOX"
  BOX_IP=$(on "hostname -I | cut -d' ' -f1")
  say "  $BOX is $BOX_IP, $((free / 1048576)) GB free."
}

prepped() {
  for img in $(images) "$HELPER" local/wyoming-parakeet:1; do
    on "docker image inspect $img >/dev/null 2>&1" || return 1
  done
  on "[ -d \$HOME/$DST/parakeet-data ] && [ -d \$HOME/$DST/piper-data ]"
}

prep() {
  preflight
  say "Pulling images on $BOX..."
  for img in $(images) "$HELPER"; do on "docker pull -q $img >/dev/null" || die "pull failed: $img"; done
  say "Copying the compose file, Parakeet and the voice models (~700 MB)..."
  pack docker-compose.yml parakeet parakeet-data piper-data | unpack
  say "Building Parakeet on $BOX..."
  on "cd \$HOME/$DST && docker compose build -q parakeet" || die "Parakeet build failed"
  say "Prep done. Nothing was started on $BOX and nothing was stopped here."
}

go() {
  preflight
  prepped || die "run '$0 $BOX prep' first"
  [ "$(ha_code)" != 200 ] || die "a Home Assistant is already answering on $BOX"
  hdr=$(mktemp); trap 'rm -f "$hdr"' EXIT; chmod 600 "$hdr"; token_header > "$hdr"

  say "Taking a Home Assistant backup first..."
  curl -fsS -m 30 -X POST -H @"$hdr" -H 'Content-Type: application/json' -d '{}' \
    http://127.0.0.1:8123/api/services/backup/create_automatic >/dev/null || die "couldn't start the backup"
  i=0
  while sleep 10; do
    state=$(curl -fsS -m 10 -H @"$hdr" http://127.0.0.1:8123/api/states/sensor.backup_backup_manager_state | grep -o '"state":"[a-z_]*"' || true)
    [ "$state" = '"state":"idle"' ] && break
    i=$((i + 1)); [ "$i" -lt 60 ] || die "backup still running after 10 minutes; nothing was stopped"
  done

  say "Stopping voice on Avrana (downtime starts)..."
  (cd "$SRC" && docker compose stop $SERVICES)

  say "Copying config, .env and the wake log..."
  pack docker-compose.yml .env config wake-report.py parakeet parakeet-data/heard.jsonl | unpack \
    || { say "Copy failed. Starting Avrana's copy again."; (cd "$SRC" && docker compose start $SERVICES); exit 1; }
  # speech-to-phrase is retired: don't let its compose profile start it there.
  on "sed -i '/^COMPOSE_PROFILES=/d' \$HOME/$DST/.env"

  say "Starting on $BOX..."
  on "cd \$HOME/$DST && docker compose up -d $SERVICES"
  i=0
  until [ "$(ha_code)" = 200 ]; do
    sleep 5; i=$((i + 1))
    [ "$i" -lt 60 ] || die "Home Assistant on $BOX didn't answer in 5 minutes. Roll back: sh $0 $BOX rollback"
  done
  say "Home Assistant is up on $BOX."

  say "Waiting for the puck to connect..."
  i=0
  # The token goes over ssh's stdin into a private temp file there, never onto a command line.
  until on "f=\$(mktemp); cat > \$f; curl -fsS -m 5 -H @\$f http://127.0.0.1:8123/api/states/$PUCK; rm -f \$f" < "$hdr" 2>/dev/null | grep -q '"state":"idle"'; do
    sleep 5; i=$((i + 1))
    [ "$i" -lt 36 ] || { say "The puck hasn't connected after 3 minutes. Check Settings > Devices > ESPHome on $BOX, or roll back."; break; }
  done
  [ "$i" -lt 36 ] && say "The puck is connected."

  ssh -o BatchMode=yes "$NETBOX" "sed -i 's#//[0-9.]*:8123/#//$BOX_IP:8123/#' \$HOME/$HOOK" \
    && say "Kitchen backups now report to $BOX_IP." \
    || say "Couldn't update $HOOK on $NETBOX: change its address to $BOX_IP by hand."

  say ""
  say "Moved. Now: open http://$BOX_IP:8123, then say \"Hey Jimmy, what's running low?\""
  say "Point the HA app on your phone at http://$BOX_IP:8123."
  say "If anything is wrong: sh $0 $BOX rollback"
}

rollback() {
  say "Stopping $BOX's copy..."
  on "cd \$HOME/$DST && docker compose stop $SERVICES" || say "  (couldn't reach $BOX; make sure its Home Assistant is off before going on)"
  say "Starting Avrana's copy..."
  (cd "$SRC" && docker compose start $SERVICES)
  ssh -o BatchMode=yes "$NETBOX" "sed -i 's#//[0-9.]*:8123/#//$AVRANA_IP:8123/#' \$HOME/$HOOK" || true
  say "Back on Avrana. Anything changed in Home Assistant on $BOX since the move isn't here."
}

check() {
  preflight
  if prepped; then say "  Prep is done."; else say "  Prep not done yet: sh $0 $BOX prep"; fi
  [ "$(ha_code)" != 200 ] && say "  No Home Assistant running on $BOX yet (good)." || say "  A Home Assistant is ALREADY running on $BOX."
  say "  Images: $(images | tr '\n' ' ')"
  say "Nothing was changed."
}

main() {
  BOX="${1:-}"; step="${2:-check}"
  [ -n "$BOX" ] || die "usage: sh $0 <box> check|prep|go|rollback"
  case "$step" in
    check) check ;;
    prep) prep ;;
    go) go ;;
    rollback) rollback ;;
    *) die "unknown step: $step" ;;
  esac
}

main "$@"
