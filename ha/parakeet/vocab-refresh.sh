#!/bin/sh
# Hourly (cron on the G9): rebuild the puck's correction vocabulary from Kitchen Brain
# and Home Assistant. The Parakeet server re-reads the file when it changes (no restart).
# A failed build keeps the previous file.
set -eu
dir="${PARAKEET_FIX_DATA:-$HOME/parakeet-fix/data}"
here="$(dirname "$0")"
docker cp "$here/vocab_build.py" home-assistant:/tmp/vocab_build.py
cat "$HOME/.config/ha-ops/token" | docker exec -i home-assistant python3 /tmp/vocab_build.py > "$dir/vocab.json.part"
python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert len(d["phrases"]) > 20, "too few names"' "$dir/vocab.json.part"
if cmp -s "$dir/vocab.json.part" "$dir/vocab.json" 2>/dev/null; then
  rm "$dir/vocab.json.part"
else
  mv "$dir/vocab.json.part" "$dir/vocab.json"
fi
