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
# fake ssh/scp: record what would leave the box (scp: the last argument is the destination, the one before it the file)
cat > "$t/bin/ssh" <<'A'
#!/bin/sh
echo "ssh $*" >> "$FAKE_LOG"
A
cat > "$t/bin/scp" <<'A'
#!/bin/sh
for a in "$@"; do f=$prev; prev=$a; done
echo "scp $f $prev" >> "$FAKE_LOG"
A
chmod +x "$t/bin/age" "$t/bin/ssh" "$t/bin/scp"
export FAKE_LOG="$t/net.log"; : > "$FAKE_LOG"
export PATH="$t/bin:$PATH" HOME="$t/home" KB_DIR="$t/kb" KB_BACKUP_COPY_TO=none
export KB_DUMP_CMD='printf "CREATE TABLE public.items (id int);\n--\n-- PostgreSQL database dump complete\n--\n"'
fail() { echo "FAIL: $*" >&2; exit 1; }

# 1. default dir cannot be created -> falls back to ~/kitchen/backups, warns, still 0600
mkdir -p "$t/home/kitchen/backups"
touch "$t/nofile"; KB_BACKUP_DIR="$t/nofile/x" sh "$here/backup-db.sh" 2> "$t/err" >/dev/null
grep -q "not writable" "$t/err" || fail "no fallback warning"
f=$(ls "$t/home/kitchen/backups"/kitchen-brain-*.sql.gz); [ "$(stat -c %a "$f")" = 600 ] || fail "dump not 0600"

# 2. target dir present, no recipients -> plain, 0600, dir 0700
mkdir -p "$t/srv"
KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1
f=$(ls "$t/srv"/kitchen-brain-*.sql.gz); [ "$(stat -c %a "$f")" = 600 ] || fail "plain dump not 0600"
[ "$(stat -c %a "$t/srv")" = 700 ] || fail "dir not 0700"
[ ! -s "$FAKE_LOG" ] || fail "KB_BACKUP_COPY_TO=none must not copy anything"
rm -f "$t/srv"/kitchen-brain-*

# 2b. no recipients, default destination: the plain dump IS copied to Avrana (production behaviour since before the rc)
: > "$FAKE_LOG"
env -u KB_BACKUP_COPY_TO KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1
grep -q "^scp .*kitchen-brain-[0-9-]*\.sql\.gz avrana:backups/kitchen-brain/$" "$FAKE_LOG" || fail "plain dump not copied to avrana: $(cat "$FAKE_LOG")"
rm -f "$t/srv"/kitchen-brain-*

: > "$FAKE_LOG"
# 3. recipients + age -> only the .age file remains, no plaintext
echo "age1fakerecipient" > "$t/srv/.age-recipients"
sleep 1; KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1
ls "$t/srv"/kitchen-brain-*.sql.gz.age >/dev/null || fail "no encrypted file"
[ -z "$(ls "$t/srv" | grep -E 'sql\.gz$|\.part$' || true)" ] || fail "plaintext or part file left behind"
head -c 4 "$t/srv"/kitchen-brain-*.age | grep -q '^AGE:' || fail "not encrypted"
[ ! -s "$FAKE_LOG" ] || fail "KB_BACKUP_COPY_TO=none must not copy anything"

# 3b. recipients: the default copy sends the encrypted file only
: > "$FAKE_LOG"; rm -f "$t/srv"/kitchen-brain-*
sleep 1; env -u KB_BACKUP_COPY_TO KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1
grep -q "^scp .*\.sql\.gz\.age avrana:backups/kitchen-brain/$" "$FAKE_LOG" || fail "encrypted dump not copied: $(cat "$FAKE_LOG")"
! grep -q "^scp .*\.sql\.gz avrana" "$FAKE_LOG" || fail "a plain dump left the box although recipients exist"

# 3c. recipients but age missing: dump stays plain on the G9 and is NOT copied off-box
: > "$FAKE_LOG"; rm -f "$t/srv"/kitchen-brain-*; mv "$t/bin/age" "$t/age.off"
sleep 1; env -u KB_BACKUP_COPY_TO KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>"$t/err"
mv "$t/age.off" "$t/bin/age"
grep -q "not installed" "$t/err" || fail "no warning without age"
! grep -q "^scp" "$FAKE_LOG" || fail "plain dump copied although recipients exist: $(cat "$FAKE_LOG")"
rm -f "$t/srv/.age-recipients" "$t/srv"/kitchen-brain-*

# 3d. configurable fallback dir, used when the main dir cannot be written (a file where the dir should be)
touch "$t/blocked"; mkdir -p "$t/fb"
KB_BACKUP_DIR="$t/blocked/sub" KB_BACKUP_FALLBACK_DIR="$t/fb" sh "$here/backup-db.sh" 2> "$t/err" >/dev/null
grep -q "not writable" "$t/err" || fail "no warning for unwritable dir"
ls "$t/fb"/kitchen-brain-*.sql.gz >/dev/null || fail "fallback dir not used"
echo "age1fakerecipient" > "$t/srv/.age-recipients"

# 4. an empty dump is not a backup and leaves nothing
rm -f "$t/srv"/kitchen-brain-*
if KB_DUMP_CMD='echo nothing' KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1; then fail "empty dump accepted"; fi
[ -z "$(ls "$t/srv" | grep -E '^kitchen-brain' || true)" ] || fail "partial file left"

# 5. pg_dump dying half way is a failure even though the part that was written already holds the items table (L9:
#    in `dump | gzip` gzip's good exit status hid it). Nothing is kept, nothing is copied off the box.
: > "$FAKE_LOG"; rm -f "$t/srv/.age-recipients"
if KB_DUMP_CMD='printf "CREATE TABLE public.items (id int);\nINSERT 1\n"; exit 3' KB_BACKUP_COPY_TO=avrana:x/ KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>"$t/err"; then fail "a dump that exited 3 was accepted"; fi
grep -q "pg_dump failed" "$t/err" || fail "no failure message: $(cat "$t/err")"
[ -z "$(ls "$t/srv" | grep -E '^kitchen-brain' || true)" ] || fail "partial dump kept after a failed pg_dump"
[ ! -s "$FAKE_LOG" ] || fail "a failed dump was copied off the box"

# 5b. a dump that exits 0 but was cut off (no end marker) is refused too
if KB_DUMP_CMD='printf "CREATE TABLE public.items (id int);\nINSERT 1\n"' KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>"$t/err"; then fail "a truncated dump was accepted"; fi
grep -q "incomplete" "$t/err" || fail "no incomplete message"
[ -z "$(ls "$t/srv" | grep -E '^kitchen-brain' || true)" ] || fail "truncated dump kept"

# 6. LOW 8: killed (SIGTERM, as at shutdown) in the middle of the dump, the plaintext .sql.part is removed, not left
#    behind next to the encrypted dumps. (The shell runs its trap when the foreground dump command returns.)
rm -f "$t/srv"/kitchen-brain-* "$t/srv"/.age-recipients
KB_DUMP_CMD='printf "CREATE TABLE public.items (id int);\nINSERT secret row\n"; sleep 2' KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1 &
pid=$!; sleep 1
ls "$t/srv" | grep -q '\.sql\.part$' || fail "the test never saw the partial dump"
kill -TERM "$pid"; wait "$pid" || true; sleep 1
[ -z "$(ls -A "$t/srv" | grep -E '\.part$' || true)" ] || fail "a plaintext .part file was left after the script was killed: $(ls -A "$t/srv")"

# 7. LOW 8: a .part left by a run that was killed hard (SIGKILL, power) is swept at the next start; a fresh one
#    (another run in progress) is not touched.
printf 'plaintext secret row\n' > "$t/srv/kitchen-brain-20200101-000000.sql.part"; touch -d '2 hours ago' "$t/srv/kitchen-brain-20200101-000000.sql.part"
printf 'x' > "$t/srv/kitchen-brain-20200102-000000.part"; touch -d '2 hours ago' "$t/srv/kitchen-brain-20200102-000000.part"
printf 'x' > "$t/srv/kitchen-brain-20200103-000000.sql.part"
sleep 1; KB_BACKUP_DIR="$t/srv" sh "$here/backup-db.sh" >/dev/null 2>&1
[ ! -e "$t/srv/kitchen-brain-20200101-000000.sql.part" ] && [ ! -e "$t/srv/kitchen-brain-20200102-000000.part" ] || fail "stale partial dumps were not swept"
[ -e "$t/srv/kitchen-brain-20200103-000000.sql.part" ] || fail "a fresh partial (maybe a run in progress) was removed"
echo "ok: backup-db tests passed"
