#!/bin/sh
# Nightly Kitchen Brain database backup (cron on NetBox, 03:30 UTC = 7:30 pm Pacific, when NetBox is most likely on).
# A gzipped pg_dump in ~/kitchen/backups, plus a copy on Avrana so one dead
# disk does not take the household's lists with it. Keeps 30 days in each place.
# Each run tells Home Assistant how it went (ha/kitchen_alerts.yaml) if
# ~/kitchen/backups/.ha-webhook holds the webhook URL; that file stays off the repo.
# Restore: gunzip -c FILE | docker compose -f docker-compose.dev.yml exec -T db psql -U brain -d kitchen_brain
set -eu
cd "$HOME/kitchen/kitchen-brain"
out="$HOME/kitchen/backups"
hook="$out/.ha-webhook"
mkdir -p "$out"

report() { # report true|false "what happened"
  [ -r "$hook" ] || return 0
  curl -fsS -m 10 -X POST -H 'Content-Type: application/json' \
    -d "{\"ok\": $1, \"detail\": \"$2\"}" "$(cat "$hook")" >/dev/null \
    || echo "could not tell Home Assistant" >&2
}
trap 'rc=$?; [ "$rc" -eq 0 ] || report false "The kitchen backup failed."' EXIT

file="$out/kitchen-brain-$(date +%Y%m%d-%H%M%S).sql.gz"
docker compose -f docker-compose.dev.yml exec -T db pg_dump -U brain -d kitchen_brain --clean --if-exists | gzip > "$file.part"
# A dump without the items table is not a backup.
gunzip -c "$file.part" | grep -q "CREATE TABLE public.items" || { echo "backup looks empty: $file.part" >&2; exit 1; }
mv "$file.part" "$file"
find "$out" -name 'kitchen-brain-*.sql.gz' -mtime +30 -delete
if ssh -o BatchMode=yes -o ConnectTimeout=10 avrana 'mkdir -p ~/backups/kitchen-brain && find ~/backups/kitchen-brain -name "kitchen-brain-*.sql.gz" -mtime +30 -delete' \
  && scp -q -o BatchMode=yes "$file" avrana:backups/kitchen-brain/; then
  report true "Saved on NetBox and Avrana."
else
  echo "copy to Avrana failed; local backup kept: $file" >&2
  report false "The kitchen backup was saved on NetBox, but the copy to Avrana failed."
fi
echo "ok $file"
