#!/usr/bin/env bash
# Starts the job-runner stand-in (contract of RULES2) on 127.0.0.1:8710 in a throwaway node container (run on NetBox).
# Token: the file ~/sprint-ws3-data/jobs-token (created here with a random value if missing; it is a throwaway eval token).
# Needs shim files at ~/sprint-ws3-data/shim/ (copy tools/receipt-eval/jobs-shim.mjs and receipt-extract.prompt.txt there).
set -eu
d="$HOME/sprint-ws3-data"
[ -s "$d/jobs-token" ] || { head -c 24 /dev/urandom | base64 | tr -d '/+=' > "$d/jobs-token"; chmod 600 "$d/jobs-token"; }
docker rm -f s2-ws3-shim >/dev/null 2>&1 || true
docker run --rm -d --name s2-ws3-shim --network host --cpus 0.5 --memory 512m \
  -v "$d/shim:/shim:ro" -v "$d/jobs-token:/token:ro" -e JOBS_TOKEN_FILE=/token -e JOBS_PORT=8710 -e LLAMA_URL=http://127.0.0.1:18110 \
  node:22-bookworm node /shim/jobs-shim.mjs >/dev/null
for i in $(seq 1 20); do curl -sf http://127.0.0.1:8710/v1/health >/dev/null 2>&1 && { echo "shim up"; exit 0; }; sleep 1; done
echo "shim did not come up" >&2; docker logs --tail 20 s2-ws3-shim >&2; exit 1
