#!/bin/sh
# Weekly TTS cache warm (cron on the G9, after phrase-report.sh). See tts-warm.py.
set -eu
out="$HOME/kitchen/voice-reports"; mkdir -p "$out"
state="$out/tts-warm-state.json"; [ -f "$state" ] || echo '{}' > "$state"
key=$(sed -n 's/^BRAIN_API_KEY=//p' "$HOME/kitchen/kitchen-brain/.env" 2>/dev/null | head -1)
docker cp "$(dirname "$0")/tts-warm.py" home-assistant:/tmp/tts-warm.py
{ cat "$HOME/.config/ha-ops/token"; tr -d '\n' < "$state"; echo; echo "$key"; } \
  | docker exec -i home-assistant python3 /tmp/tts-warm.py "$@" > "$out/tts-warm-latest.md.part"
case " $* " in *" --dry-run "*) cat "$out/tts-warm-latest.md.part"; rm -f "$out/tts-warm-latest.md.part"; exit 0;; esac
docker cp home-assistant:/tmp/tts-warm-state.json "$state.part" && mv "$state.part" "$state"
mv "$out/tts-warm-latest.md.part" "$out/tts-warm-latest.md"
cat "$out/tts-warm-latest.md" >> "$out/tts-warm.log"; echo >> "$out/tts-warm.log"
cat "$out/tts-warm-latest.md"
