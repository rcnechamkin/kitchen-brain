#!/bin/sh
# Test for ops/restore-db.sh against a throwaway Postgres (a stand-in `docker` runs psql directly; synthetic rows only).
# Run: PGHOST=127.0.0.1 PGPORT=5432 PGUSER=brain sh ops/test-restore-db.sh   (needs psql and pg_dump; makes and drops its own database)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d); db=kb_restore_test_$$
trap 'psql -qX -d postgres -c "DROP DATABASE IF EXISTS $db WITH (FORCE)" >/dev/null 2>&1; rm -rf "$t"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
printf '#!/bin/sh\nshift 4\nexec psql "$@"\n' > "$t/docker"; chmod +x "$t/docker"
sql() { psql -XAtq -v ON_ERROR_STOP=1 -d "$db" "$@"; }
restore() { PATH="$t:$PATH" sh "$here/restore-db.sh" --container x --user "${PGUSER:-$(id -un)}" --db "$db" "$@"; }
psql -qX -v ON_ERROR_STOP=1 -d postgres -c "CREATE DATABASE $db"

# The old version's database, backed up.
sql -c "CREATE TABLE items (id int PRIMARY KEY, name text)" -c "INSERT INTO items VALUES (1, 'eggs')"
pg_dump -d "$db" --clean --if-exists | gzip > "$t/old.sql.gz"
# The upgrade: a new table that points at the old one, and a change made since.
sql -c "CREATE TABLE receipt_lines (item_id int REFERENCES items(id))" -c "INSERT INTO items VALUES (2, 'milk')"

restore --file "$t/old.sql.gz" >/dev/null 2>&1 && fail "a non-empty database was replaced without --force"
[ "$(sql -c 'SELECT count(*) FROM items')" = 2 ] || fail "refusing changed something"

# A dump that breaks half way leaves the live data as it was.
gunzip -c "$t/old.sql.gz" | sed 's/^COPY public.items /COPY public.nope /' | gzip > "$t/bad.sql.gz"
restore --file "$t/bad.sql.gz" --force >/dev/null 2>&1 && fail "a broken dump was reported as restored"
[ "$(sql -c 'SELECT count(*) FROM items')" = 2 ] || fail "a failed restore changed the data"

# Rolling back over the upgraded schema works and leaves nothing of the new version.
restore --file "$t/old.sql.gz" --force >/dev/null 2>"$t/err" || fail "rollback failed: $(cat "$t/err")"
[ "$(sql -c 'SELECT string_agg(name, $$,$$) FROM items')" = eggs ] || fail "wrong rows after the rollback"
[ "$(sql -c "SELECT count(*) FROM pg_tables WHERE schemaname = 'public'")" = 1 ] || fail "a newer table was left behind"
echo "ok: restore-db tests passed"
