#!/bin/sh
# Prints a QR that sets this phone's household key: scan it with the phone camera, open the link.
# The key comes from .env and only appears in the QR (and the phone's address bar for a moment).
# Usage (on the G9): ~/kitchen/kitchen-brain/ops/key-qr.sh [http://10.0.0.58:8600]
set -eu
cd "$(dirname "$0")/.."
base=${1:-http://10.0.0.58:8600}
key=$(grep '^BRAIN_API_KEY=' .env | cut -d= -f2-)
[ -n "$key" ] || { echo "no BRAIN_API_KEY in .env" >&2; exit 1; }
docker run --rm -e URL="$base/#household-key=$key" alpine:3 sh -c 'apk add -q libqrencode-tools >/dev/null && qrencode -t ansiutf8 "$URL"'
echo "Scan with the phone camera, open the link in Safari. If the app is on the home screen, open it once from there afterwards."
