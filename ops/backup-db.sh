#!/bin/sh
# Nightly Kitchen Brain database backup (cron on NetBox, 03:30 UTC = 7:30 pm Pacific, when NetBox is most likely on).
# A gzipped pg_dump in ~/kitchen/backups, plus a copy on Avrana so one dead
# disk does not take the household's lists with it. Keeps 30 days in each place.
# Restore: gunzip -c FILE | docker compose -f docker-compose.dev.yml exec -T db psql -U brain -d kitchen_brain
set -eu
cd "$HOME/kitchen/kitchen-brain"
out="$HOME/kitchen/backups"
mkdir -p "$out"
file="$out/kitchen-brain-$(date +%Y%m%d-%H%M%S).sql.gz"
docker compose -f docker-compose.dev.yml exec -T db pg_dump -U brain -d kitchen_brain --clean --if-exists | gzip > "$file.part"
# A dump without the items table is not a backup.
gunzip -c "$file.part" | grep -q "CREATE TABLE public.items" || { echo "backup looks empty: $file.part" >&2; exit 1; }
mv "$file.part" "$file"
find "$out" -name 'kitchen-brain-*.sql.gz' -mtime +30 -delete
ssh -o BatchMode=yes -o ConnectTimeout=10 avrana 'mkdir -p ~/backups/kitchen-brain && find ~/backups/kitchen-brain -name "kitchen-brain-*.sql.gz" -mtime +30 -delete' \
  && scp -q -o BatchMode=yes "$file" avrana:backups/kitchen-brain/ \
  || echo "copy to Avrana failed; local backup kept: $file" >&2
echo "ok $file"
