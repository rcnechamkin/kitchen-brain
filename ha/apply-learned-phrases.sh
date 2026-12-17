#!/bin/sh
# Apply the weekly report's suggested fixed phrases (owner-approved; never run by cron).
#   sh apply-learned-phrases.sh            check with HA's parser, apply, reload, verify
#   sh apply-learned-phrases.sh --check    check only
#   sh apply-learned-phrases.sh --rollback restore the previous learned.yaml and reload
# Edit ~/kitchen/voice-reports/suggested-sentences.yaml first to drop lines you don't want;
# their checks in suggested-sentences.json are skipped.
set -eu
here="$(dirname "$0")"
dir="$HOME/kitchen/voice-reports"
docker cp "$here/learned_apply.py" home-assistant:/tmp/learned_apply.py
case "${1:-}" in
  --rollback) cat "$HOME/.config/ha-ops/token" | docker exec -i home-assistant python3 /tmp/learned_apply.py rollback; exit ;;
  --check) cmd=check ;;
  *) cmd=apply ;;
esac
docker cp "$dir/suggested-sentences.yaml" home-assistant:/tmp/suggested-sentences.yaml
docker cp "$dir/suggested-sentences.json" home-assistant:/tmp/suggested-sentences.json
cat "$HOME/.config/ha-ops/token" | docker exec -i home-assistant python3 /tmp/learned_apply.py "$cmd" /tmp/suggested-sentences.yaml /tmp/suggested-sentences.json
