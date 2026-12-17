#!/usr/bin/env bash
# Runs on the Home Assistant host. Keeps the speech recognizer's phrase list in
# step with the Kitchen Brain catalog: fetch the generated file and, only if it
# changed, restart speech-to-phrase so it retrains (about 30 seconds).
set -euo pipefail

main() {
  local url="${KITCHEN_URL:-http://10.0.0.144:8600}/api/v1/voice/sentences.yaml"
  local dir="${SENTENCES_DIR:-$HOME/avrana/services/home-assistant/speech-to-phrase/custom_sentences/en}"
  local new
  new="$(mktemp)"
  trap "rm -f '$new'" EXIT
  # The phrase file is behind Kitchen Brain's API key (S-11) once one is set.
  local key=()
  [[ -n "${KITCHEN_API_KEY:-}" ]] && key=(-H "X-API-Key: $KITCHEN_API_KEY")
  curl -fsS -m 20 "${key[@]}" "$url" -o "$new"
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
