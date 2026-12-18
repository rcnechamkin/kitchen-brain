#!/bin/sh
# Weekly TTS cache warm (cron on the G9, after phrase-report.sh). See tts-warm.py.
# Fails loudly (stderr, non-zero, state untouched) when the HA token is missing or Kitchen Brain
# wants/refuses its API key (ha/kb-key.sh finds the key; no key anywhere = key OFF, nothing sent).
set -eu
here="$(dirname "$0")"
. "$here/kb-key.sh"
tok="$(ha_token)"
key="$(kb_key)"
out="$HOME/kitchen/voice-reports"; mkdir -p "$out"
state="$out/tts-warm-state.json"; [ -f "$state" ] || echo '{}' > "$state"
docker cp "$here/tts-warm.py" home-assistant:/tmp/tts-warm.py
docker cp "$here/kbauth.py" home-assistant:/tmp/kbauth.py
rc=0
{ printf '%s\n' "$tok"; tr -d '\n' < "$state"; echo; printf '%s\n' "$key"; } \
  | docker exec -i home-assistant python3 /tmp/tts-warm.py "$@" > "$out/tts-warm-latest.md.part" || rc=$?
if [ "$rc" -ne 0 ]; then
  rm -f "$out/tts-warm-latest.md.part"
  echo "$(date -Is) ERROR tts warm failed (exit $rc); cache and state left as they were" >&2
  exit "$rc"
fi
case " $* " in *" --dry-run "*) cat "$out/tts-warm-latest.md.part"; rm -f "$out/tts-warm-latest.md.part"; exit 0;; esac
docker cp home-assistant:/tmp/tts-warm-state.json "$state.part" && mv "$state.part" "$state"
mv "$out/tts-warm-latest.md.part" "$out/tts-warm-latest.md"
cat "$out/tts-warm-latest.md" >> "$out/tts-warm.log"; echo >> "$out/tts-warm.log"
cat "$out/tts-warm-latest.md"
