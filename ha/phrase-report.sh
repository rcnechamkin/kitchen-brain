#!/bin/sh
# Weekly voice report (cron on the G9). See phrase-report.py.
set -eu
out="$HOME/kitchen/voice-reports"; mkdir -p "$out"
f="$out/voice-$(date +%F).md"
docker cp "$(dirname "$0")/phrase-report.py" home-assistant:/tmp/phrase-report.py
{ cat "$HOME/.config/ha-ops/token"; docker exec parakeet cat /data/heard.jsonl; } \
  | docker exec -i home-assistant python3 /tmp/phrase-report.py "$@" > "$f.part"
mv "$f.part" "$f"; cp "$f" "$out/latest.md"; echo "$f"
