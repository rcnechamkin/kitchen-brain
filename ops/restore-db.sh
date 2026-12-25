#!/bin/sh
# Restore a Kitchen Brain dump made by ops/backup-db.sh (.sql.gz or .sql.gz.age) into the database container.
#
#   sh ops/restore-db.sh --file FILE [--identity AGE_KEY] --container NAME [--user brain] [--db kitchen_brain] [--force]
#
# Safe by order: the file is decrypted and checked FIRST (nothing is touched if the key is wrong or the dump is cut
# off), the target database must be empty unless --force (the dump is a --clean dump: restoring over live data
# replaces it), and the load is one transaction (all or nothing). Prints per-table row counts, never row contents.
# Stop the API first (docker stop kitchen-brain-api-1) so nothing writes while you restore; start it afterwards.
# The age key (private) lives on the owner's USB stick / password manager, never on the G9.
# Proven on a throwaway container by the NetBox restore proof (kern: ops/g9/drill/restore-proof.sh).
set -eu
umask 077
file="" id="" ctr="" user=brain db=kitchen_brain force=0
while [ $# -gt 0 ]; do
  case $1 in
    --file) file=$2; shift ;; --identity) id=$2; shift ;; --container) ctr=$2; shift ;;
    --user) user=$2; shift ;; --db) db=$2; shift ;; --force) force=1 ;;
    -h|--help) sed -n '2,11p' "$0"; exit 0 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac; shift
done
[ -n "$file" ] && [ -n "$ctr" ] || { sed -n '2,11p' "$0" >&2; exit 2; }
[ -r "$file" ] || { echo "cannot read $file" >&2; exit 1; }
work=$(mktemp -d "$( [ -d /dev/shm ] && echo /dev/shm || echo "${TMPDIR:-/tmp}" )/kb-restore.XXXXXX")
trap 'rm -rf "$work"' EXIT
case $file in
  *.age)
    [ -n "$id" ] && [ -r "$id" ] || { echo "an .age file needs --identity KEYFILE" >&2; exit 1; }
    command -v age >/dev/null || { echo "age is not installed" >&2; exit 1; }
    age -d -i "$id" -o "$work/dump.sql.gz" "$file" || { echo "could not decrypt $file with that key; nothing was changed" >&2; exit 1; } ;;
  *) cp "$file" "$work/dump.sql.gz" ;;
esac
gzip -t "$work/dump.sql.gz" || { echo "dump is not a valid gzip file; nothing was changed" >&2; exit 1; }
gunzip -c "$work/dump.sql.gz" >"$work/dump.sql"
grep -q "PostgreSQL database dump complete" "$work/dump.sql" || { echo "dump is cut off (no end marker); nothing was changed" >&2; exit 1; }
grep -q "CREATE TABLE public.items" "$work/dump.sql" || { echo "dump has no items table; nothing was changed" >&2; exit 1; }
psql_in() { docker exec -i "$ctr" psql -XAtq -v ON_ERROR_STOP=1 -U "$user" -d "$db" "$@"; }
have=$(psql_in -c "SELECT count(*) FROM pg_tables WHERE schemaname = 'public'")
if [ "$have" -gt 0 ] && [ "$force" != 1 ]; then
  echo "database $db already has $have tables; restoring replaces them. Re-run with --force if that is what you want." >&2
  exit 1
fi
# A --clean dump only drops the tables it knows. After an upgrade the live database has newer tables that point at them, so
# the drops fail and the way back to the old version is shut: empty the schema first, in the same transaction.
{ [ "$have" -eq 0 ] || echo 'DROP SCHEMA public CASCADE; CREATE SCHEMA public;'; cat "$work/dump.sql"; } | psql_in --single-transaction >/dev/null
echo "restored $file into $ctr/$db. Rows per table:"
psql_in <<'SQL' | awk -F'|' '{printf "  %-28s %s\n", $1, $2}'
SELECT table_name, (xpath('/row/c/text()', query_to_xml(format('SELECT count(*) AS c FROM %I.%I', table_schema, table_name), false, true, '')))[1]::text
  FROM information_schema.tables WHERE table_schema = 'public' AND table_type = 'BASE TABLE' ORDER BY 1;
SQL
