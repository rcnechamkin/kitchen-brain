#!/bin/sh
# Sourced by the voice job wrappers on the G9 (vocab-refresh.sh, phrase-report.sh, tts-warm.sh,
# kitchen-voice-sync.sh):  . "$(dirname "$0")/kb-key.sh"
#
#   kb_key       prints Kitchen Brain's API key, or nothing when none is configured (key OFF).
#                Order: $KITCHEN_API_KEY, $BRAIN_API_KEY, the first line of $KB_API_KEY_FILE,
#                `kitchen_brain_api_key:` in $HA_SECRETS_FILE (HA's own secrets.yaml, the key
#                ha/kitchen_package.yaml sends), BRAIN_API_KEY= in $KB_ENV_FILE (default
#                ~/kitchen/kitchen-brain/.env, the file the server itself starts from).
#   kb_key_line  prints `KBKEY=<key>` (one line) when there is a key, nothing otherwise: the
#                optional line the jobs read from stdin after the HA token.
#   ha_token     prints the HA token from $HA_TOKEN_FILE (default ~/.config/ha-ops/token); exits the
#                calling script with a clear message when the file is missing or empty.
#
# The key goes to jobs on stdin only, never in an argument or the environment of a child (ps shows
# both). Nothing here ever echoes a key to a log.
kb_key() {
  if [ -n "${KITCHEN_API_KEY:-}" ]; then printf '%s\n' "$KITCHEN_API_KEY"; return 0; fi
  if [ -n "${BRAIN_API_KEY:-}" ]; then printf '%s\n' "$BRAIN_API_KEY"; return 0; fi
  if [ -n "${KB_API_KEY_FILE:-}" ]; then
    [ -r "$KB_API_KEY_FILE" ] || { echo "$(date -Is) ERROR KB_API_KEY_FILE=$KB_API_KEY_FILE is not readable" >&2; return 1; }
    head -n 1 "$KB_API_KEY_FILE" | tr -d '\r\n'; echo; return 0
  fi
  if [ -n "${HA_SECRETS_FILE:-}" ] && [ -r "$HA_SECRETS_FILE" ]; then
    k="$(sed -n 's/^kitchen_brain_api_key:[[:space:]]*//p' "$HA_SECRETS_FILE" | head -n 1 | tr -d '\r"'"'"' ')"
    if [ -n "$k" ]; then printf '%s\n' "$k"; return 0; fi
  fi
  env_file="${KB_ENV_FILE:-$HOME/kitchen/kitchen-brain/.env}"
  if [ -r "$env_file" ]; then
    sed -n 's/^BRAIN_API_KEY=//p' "$env_file" | head -n 1 | tr -d '\r"'"'"
  fi
  return 0
}

kb_key_line() {
  k="$(kb_key)" || return 1
  [ -n "$k" ] && printf 'KBKEY=%s\n' "$k"
  return 0
}

ha_token() {
  f="${HA_TOKEN_FILE:-$HOME/.config/ha-ops/token}"
  t=""
  [ -r "$f" ] && t="$(head -n 1 "$f" | tr -d '\r\n')"
  if [ -z "$t" ]; then
    echo "$(date -Is) ERROR no Home Assistant token in $f" >&2
    exit 4
  fi
  printf '%s\n' "$t"
}
