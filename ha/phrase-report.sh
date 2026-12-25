#!/bin/sh
# Weekly voice report (cron on the G9). See phrase-report.py.
# Reads both transcript logs: the original parakeet container (until 2026-12-16) and
# parakeet-fix (household-vocabulary correction, from 2026-12-16).
# Fails loudly (stderr, non-zero, no new report file) if the HA token is missing or Kitchen Brain
# wants/refuses its API key; the key comes from ha/kb-key.sh and reaches the job on stdin.
set -eu
umask 077  # the reports quote what the household said
here="$(dirname "$0")"
. "$here/kb-key.sh"
tok="$(ha_token)"
key_line="$(kb_key_line)"
out="$HOME/kitchen/voice-reports"; mkdir -p "$out"
f="$out/voice-$(date +%F).md"
docker cp "$here/phrase-report.py" home-assistant:/tmp/phrase-report.py
docker cp "$here/kbauth.py" home-assistant:/tmp/kbauth.py
docker cp "$here/voice-test-windows.txt" home-assistant:/tmp/voice-test-windows.txt
docker exec home-assistant mkdir -p /tmp/voice-report
{
  printf '%s\n' "$tok"
  [ -z "$key_line" ] || printf '%s\n' "$key_line"
  docker exec parakeet cat /data/heard.jsonl 2>/dev/null || true
  cat "${PARAKEET_FIX_DATA:-$HOME/parakeet-fix/data}/heard.jsonl" 2>/dev/null || true
} | docker exec -i home-assistant python3 /tmp/phrase-report.py --out-dir /tmp/voice-report "$@" > "$f.part" || {
  rc=$?; rm -f "$f.part"
  echo "$(date -Is) ERROR phrase report failed (exit $rc); no new report written" >&2
  exit "$rc"
}
mv "$f.part" "$f"; cp "$f" "$out/latest.md"
for x in yaml json; do
  docker cp "home-assistant:/tmp/voice-report/suggested-sentences.$x" "$out/suggested-sentences.$x" 2>/dev/null || rm -f "$out/suggested-sentences.$x"
done
# Reports quote transcripts: keep them as long as the transcript log itself (90 days), not forever.
find "$out" -maxdepth 1 -name 'voice-*.md' -mtime +90 -delete
echo "$f"
