#!/usr/bin/env bash
# Runs on the Home Assistant host. Keeps the speech recognizer's phrase list in
# step with the Kitchen Brain catalog: fetch the generated file and, only if it
# changed, restart speech-to-phrase so it retrains (about 30 seconds).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=kb-key.sh
. "$here/kb-key.sh"

main() {
  local url="${KITCHEN_URL:-http://10.0.0.144:8600}/api/v1/voice/sentences.yaml"
  local dir="${SENTENCES_DIR:-$HOME/avrana/services/home-assistant/speech-to-phrase/custom_sentences/en}"
  local new
  new="$(mktemp)"
  trap "rm -f '$new'" EXIT
  # The phrase file is behind Kitchen Brain's API key (S-11) once one is set. The key goes in a
  # curl config on stdin, not on the command line (ps shows arguments). 401/403 is loud, not an
  # empty or stale phrase list.
  local key code
  key="$(kb_key)"
  if [[ -n "$key" ]]; then
    code="$(printf 'header = "X-API-Key: %s"\n' "$key" | curl -sS -m 20 -K - -o "$new" -w '%{http_code}' "$url")" || code=000
  else
    code="$(curl -sS -m 20 -o "$new" -w '%{http_code}' "$url")" || code=000
  fi
  case "$code" in
    200) ;;
    401|403) echo "$(date -Is) ERROR Kitchen Brain refused the API key (HTTP $code) at $url" >&2; exit 2 ;;
    *) echo "$(date -Is) ERROR Kitchen Brain answered HTTP $code at $url" >&2; exit 3 ;;
  esac
  grep -q '^lists:' "$new" || { echo "unexpected reply from $url" >&2; exit 1; }
  mkdir -p "$dir"
  if ! cmp -s "$new" "$dir/kitchen.yaml"; then
    cp "$new" "$dir/kitchen.yaml"
    chmod 644 "$dir/kitchen.yaml"
    docker restart speech-to-phrase >/dev/null
    echo "$(date -Is) phrase list updated, recognizer retraining"
  fi
}

main "$@"
