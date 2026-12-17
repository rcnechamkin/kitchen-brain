#!/bin/sh
# Weekly voice report (cron on the G9). See phrase-report.py.
# Reads both transcript logs: the original parakeet container (until 2026-12-16) and
# parakeet-fix (household-vocabulary correction, from 2026-12-16).
set -eu
here="$(dirname "$0")"
out="$HOME/kitchen/voice-reports"; mkdir -p "$out"
f="$out/voice-$(date +%F).md"
docker cp "$here/phrase-report.py" home-assistant:/tmp/phrase-report.py
docker cp "$here/voice-test-windows.txt" home-assistant:/tmp/voice-test-windows.txt
docker exec home-assistant mkdir -p /tmp/voice-report
{
  cat "$HOME/.config/ha-ops/token"
  docker exec parakeet cat /data/heard.jsonl 2>/dev/null || true
  cat "${PARAKEET_FIX_DATA:-$HOME/parakeet-fix/data}/heard.jsonl" 2>/dev/null || true
} | docker exec -i home-assistant python3 /tmp/phrase-report.py --out-dir /tmp/voice-report "$@" > "$f.part"
mv "$f.part" "$f"; cp "$f" "$out/latest.md"
for x in yaml json; do
  docker cp "home-assistant:/tmp/voice-report/suggested-sentences.$x" "$out/suggested-sentences.$x" 2>/dev/null || rm -f "$out/suggested-sentences.$x"
done
echo "$f"
