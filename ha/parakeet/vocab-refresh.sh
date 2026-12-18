#!/bin/sh
# Hourly (cron on the G9): rebuild the puck's correction vocabulary from Kitchen Brain
# and Home Assistant. The Parakeet server re-reads the file when it changes (no restart).
# A failed build keeps the previous file AND says so on stderr (cron mails it; run from the
# terminal to see it): exit 2 = Kitchen Brain wants/refused the API key, 3 = Kitchen Brain
# unreachable or empty, 4 = HA token missing or refused.
# Kitchen Brain's key (when the server has one) comes from ha/kb-key.sh; the HA token from
# ~/.config/ha-ops/token. Both reach the job on stdin, never as arguments.
set -eu
dir="${PARAKEET_FIX_DATA:-$HOME/parakeet-fix/data}"
here="$(dirname "$0")"
. "$here/../kb-key.sh"
tok="$(ha_token)"
key_line="$(kb_key_line)"
docker cp "$here/vocab_build.py" home-assistant:/tmp/vocab_build.py
docker cp "$here/../kbauth.py" home-assistant:/tmp/kbauth.py
rm -f "$dir/vocab.json.part"
rc=0
{ printf '%s\n' "$tok"; [ -n "$key_line" ] && printf '%s\n' "$key_line"; true; } \
  | docker exec -i home-assistant python3 /tmp/vocab_build.py > "$dir/vocab.json.part" || rc=$?
if [ "$rc" -ne 0 ]; then
  rm -f "$dir/vocab.json.part"
  echo "$(date -Is) ERROR vocab refresh failed (exit $rc); keeping the previous vocab.json" >&2
  exit "$rc"
fi
if ! python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert len(d["phrases"]) > 20, "too few names"' "$dir/vocab.json.part"; then
  rm -f "$dir/vocab.json.part"
  echo "$(date -Is) ERROR vocab refresh produced too few names; keeping the previous vocab.json" >&2
  exit 3
fi
if cmp -s "$dir/vocab.json.part" "$dir/vocab.json" 2>/dev/null; then
  rm "$dir/vocab.json.part"
else
  mv "$dir/vocab.json.part" "$dir/vocab.json"
fi
