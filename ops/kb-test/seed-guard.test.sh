#!/usr/bin/env bash
# Checks that seed.sh refuses any target but kb-test on this machine, before it
# sends anything. curl is replaced by a stub that records calls, so nothing is
# ever reached. Run: bash ops/kb-test/seed-guard.test.sh
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
stub="$(mktemp -d)"
trap 'rm -rf "$stub"' EXIT
printf '#!/bin/sh\necho "$@" >> "%s/calls"\nexit 1\n' "$stub" > "$stub/curl"
chmod +x "$stub/curl"
fail=0
for url in http://10.0.0.144:8600 http://127.0.0.1:8600 http://localhost:8600 https://kitchen.example.net \
            http://127.0.0.1:86110 http://127.0.0.1:8611.evil.test http://evil.test/?http://127.0.0.1:8611; do
  rm -f "$stub/calls"
  out="$(PATH="$stub:$PATH" KB_TEST_URL="$url" KB_TEST_API_KEY=x bash "$here/seed.sh" 2>&1)"
  code=$?
  if [[ $code -ne 2 || -e "$stub/calls" || "$out" != *refusing* ]]; then
    echo "FAIL: $url (exit $code, calls: $(cat "$stub/calls" 2>/dev/null))"; fail=1
  else
    echo "ok: refused $url"
  fi
done
# The real target gets past the guard (it then waits on /healthz: the stub fails it, so stop it).
rm -f "$stub/calls"
PATH="$stub:$PATH" KB_TEST_URL=http://127.0.0.1:8611/ KB_TEST_API_KEY=x timeout 2 bash "$here/seed.sh" >/dev/null 2>&1
if [[ -e "$stub/calls" ]] && grep -q 'http://127.0.0.1:8611/*/healthz' "$stub/calls"; then echo "ok: kb-test allowed"; else echo "FAIL: kb-test not allowed"; fail=1; fi
exit $fail
