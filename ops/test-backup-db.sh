#!/bin/sh
# Test for ops/backup-db.sh with a fake dump and a fake age; no Docker, no network. Run: sh ops/test-backup-db.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
mkdir -p "$t/bin" "$t/kb" "$t/home"
cat > "$t/bin/age" <<'A'
#!/bin/sh
# fake age: -R recipients -o OUT IN  -> OUT = "AGE:" + IN
while [ $# -gt 0 ]; do case $1 in -R) shift;; -o) o=$2; shift;; *) i=$1;; esac; shift; done
{ printf 'AGE:'; cat "$i"; } > "$o"
A
chmod +x "$t/bin/age"
export PATH="$t/bin:$PATH" HOME="$t/home" KB_DIR="$t/kb" KB_BACKUP_COPY_TO=none
export KB_DUMP_CMD='echo "CREATE TABLE public.items (id int);"'
fail() { echo "FAIL: $*" >&2; exit 1; }

# 1. default dir missing -> falls back, warns, still 0600/0700
mkdir -p "$t/home/kitchen/backups"
KB_BACKUP_DIR="$t/nope" sh "$here/backup-db.sh" 2> "$t/err" >/dev/null
grep -q "does not exist" "$t/err" || fail "no fallback warning"
f=$(ls "$t/home/kitchen/backups"/kitchen-brain-*.sql.gz); [ "$(stat -c %a "$f")" = 600 ] || fail "dump not 0600"

# 2. target dir present, no recipients -> plain, 0600, dir 0700
mkdir -p "$t/srv"
KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1
f=$(ls "$t/srv"/kitchen-brain-*.sql.gz); [ "$(stat -c %a "$f")" = 600 ] || fail "plain dump not 0600"
[ "$(stat -c %a "$t/srv")" = 700 ] || fail "dir not 0700"
rm -f "$t/srv"/kitchen-brain-*

# 3. recipients + age -> only the .age file remains, no plaintext
echo "age1fakerecipient" > "$t/srv/.age-recipients"
sleep 1; KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1
ls "$t/srv"/kitchen-brain-*.sql.gz.age >/dev/null || fail "no encrypted file"
[ -z "$(ls "$t/srv" | grep -E 'sql\.gz$|\.part$' || true)" ] || fail "plaintext or part file left behind"
head -c 4 "$t/srv"/kitchen-brain-*.age | grep -q '^AGE:' || fail "not encrypted"

# 4. an empty dump is not a backup and leaves nothing
rm -f "$t/srv"/kitchen-brain-*
if KB_DUMP_CMD='echo nothing' KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1; then fail "empty dump accepted"; fi
[ -z "$(ls "$t/srv" | grep -E '^kitchen-brain' || true)" ] || fail "partial file left"
echo "ok: backup-db tests passed"
