#!/bin/sh
# Nightly Kitchen Brain database backup (cron on the G9, 03:30 UTC = 7:30 pm Pacific).
#
# A gzipped pg_dump, mode 0600, in a 0700 directory. Where it goes:
#   KB_BACKUP_DIR (default /srv/kern/backups/kitchen-brain: the LUKS volume, not the plain root disk).
#   If that directory cannot be created or written the script falls back to KB_BACKUP_FALLBACK_DIR
#   (default ~/kitchen/backups, the old location) and says so loudly on stderr (cron log); the owner
#   step in docs/OWNER-STEPS.md creates it.
# Optional encryption: if KB_BACKUP_AGE_RECIPIENTS (default <dir>/.age-recipients) names a file of age
#   PUBLIC recipients and `age` is installed, the dump is written as .sql.gz.age and the plaintext is
#   removed; the host can then write backups but never read them. Restore:
#   age -d -i KEY FILE | gunzip | docker compose -f docker-compose.dev.yml exec -T db psql -U brain -d kitchen_brain
# Off-box copy (best effort, never fatal): KB_BACKUP_COPY_TO (default "avrana:backups/kitchen-brain/", as before;
#   "none" turns it off). With no recipients file the plain dump is copied, as it always was. With a recipients
#   file only the encrypted file is ever copied (if age is missing the dump stays on the G9 and says so).
# Keeps 30 days. Each run tells Home Assistant how it went (ha/kitchen_alerts.yaml) if <dir>/.ha-webhook
# holds the webhook URL; that file stays off the repo.
# Plain restore: gunzip -c FILE | docker compose -f docker-compose.dev.yml exec -T db psql -U brain -d kitchen_brain
# Fixtures for the test (ops/test-backup-db.sh): KB_DIR, KB_DUMP_CMD.
set -eu
umask 077
cd "${KB_DIR:-$HOME/kitchen/kitchen-brain}"
out="${KB_BACKUP_DIR:-/srv/kern/backups/kitchen-brain}"
if ! { mkdir -p "$out" 2>/dev/null && [ -w "$out" ]; }; then
  fb="${KB_BACKUP_FALLBACK_DIR:-$HOME/kitchen/backups}"
  echo "WARNING: $out is not writable; writing to $fb on the unencrypted root disk (see docs/OWNER-STEPS.md)" >&2
  out="$fb"
fi
hook="$out/.ha-webhook"
[ -r "$hook" ] || hook="$HOME/kitchen/backups/.ha-webhook"
mkdir -p "$out"
chmod 700 "$out" 2>/dev/null || true

report() { # report true|false "what happened"
  [ -r "$hook" ] || return 0
  curl -fsS -m 10 -X POST -H 'Content-Type: application/json' \
    -d "{\"ok\": $1, \"detail\": \"$2\"}" "$(cat "$hook")" >/dev/null \
    || echo "could not tell Home Assistant" >&2
}
# The plaintext dump (`$base.sql.part`) and the other partial files must never outlive the script, however it ends:
# normal exit, failure, or a signal (SIGTERM at shutdown, SIGINT, SIGHUP). The signal traps turn the signal into an exit
# so the EXIT trap below runs (the shell runs it once the dump command in the foreground returns). A SIGKILL or a power
# cut cannot be trapped: the next run sweeps what it left (below).
base=""
cleanup() { [ -z "$base" ] || rm -f "$base.sql.part" "$base.part" "$base.age.part"; }
trap 'rc=$?; cleanup; [ "$rc" -eq 0 ] || report false "The kitchen backup failed."' EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
trap 'exit 129' HUP
# Partial files older than half an hour are from a run that died hard (a fresh one may be another run in progress).
find "$out" -maxdepth 1 \( -name 'kitchen-brain-*.part' -o -name 'kitchen-brain-*.sql.part' \) -mmin +30 -delete 2>/dev/null || true

dump() {
  if [ -n "${KB_DUMP_CMD:-}" ]; then sh -c "$KB_DUMP_CMD"; else
    docker compose -f docker-compose.dev.yml exec -T db pg_dump -U brain -d kitchen_brain --clean --if-exists
  fi
}

base="$out/kitchen-brain-$(date +%Y%m%d-%H%M%S).sql.gz"
# The dump goes to a file first, not straight into gzip: in `dump | gzip` a pg_dump that dies half way is hidden
# by gzip's exit status (POSIX sh has no pipefail), and a truncated dump that still contains the items table would
# pass the check below and be kept (and copied off-box) as a good backup. Its exit status is checked on its own.
rm -f "$base.sql.part" "$base.part"
if ! dump > "$base.sql.part"; then
  rm -f "$base.sql.part"; echo "pg_dump failed: no backup written" >&2; exit 1
fi
# A complete pg_dump ends with this line; a truncated one does not.
tail -n 5 "$base.sql.part" | grep -q "PostgreSQL database dump complete" || { rm -f "$base.sql.part"; echo "dump is incomplete (no end marker): no backup written" >&2; exit 1; }
gzip < "$base.sql.part" > "$base.part" && rm -f "$base.sql.part"
# A dump without the items table is not a backup.
gunzip -c "$base.part" | grep -q "CREATE TABLE public.items" || { rm -f "$base.part"; echo "backup looks empty: $base.part" >&2; exit 1; }

recips="${KB_BACKUP_AGE_RECIPIENTS:-$out/.age-recipients}"
if [ -r "$recips" ] && command -v age >/dev/null 2>&1; then
  age -R "$recips" -o "$base.age.part" "$base.part" && mv "$base.age.part" "$base.age" && rm -f "$base.part"
  file="$base.age"; enc=1
else
  [ -r "$recips" ] && echo "WARNING: $recips exists but age is not installed; dump left unencrypted and not copied off-box" >&2
  mv "$base.part" "$base"; file="$base"; enc=0
fi
chmod 600 "$file"
find "$out" \( -name 'kitchen-brain-*.sql.gz' -o -name 'kitchen-brain-*.sql.gz.age' \) -mtime +30 -delete

dest="${KB_BACKUP_COPY_TO:-avrana:backups/kitchen-brain/}"
if [ "$dest" = none ] || { [ "$enc" = 0 ] && [ -r "$recips" ]; }; then
  report true "Saved on the G9 only (no off-box copy)."
else
  host=${dest%%:*}; rdir=${dest#*:}
  if ssh -o BatchMode=yes -o ConnectTimeout=10 "$host" "mkdir -p $rdir && find $rdir -name 'kitchen-brain-*.sql.gz*' -mtime +30 -delete" \
    && scp -q -o BatchMode=yes "$file" "$dest"; then
    report true "Saved on the G9 and $host."
  else
    echo "copy to $host failed; local backup kept: $file" >&2
    report false "The kitchen backup was saved on the G9, but the copy to $host failed."
  fi
fi
echo "ok $file"
