#!/usr/bin/env bash
# EVALUATION helper (WS3 sprint 2). Starts llama-server on NetBox in a throwaway container, 127.0.0.1:18110.
# Binary: a copy of the prebuilt llama.cpp (build 12977, commit 1579b0254) in ~/sprint-ws3-data/llama, WITHOUT the
# libgomp.so that sits next to it in ~/sprint-models/llama (it needs glibc 2.38; the rust:1-bookworm image has 2.36).
# Run ON NetBox (ssh netbox 'bash -s' < start.sh). Idempotent. Max 3 CPUs, 7 GB container limit. Thinking is OFF.
set -eu
name=s2-ws3-llama
if docker ps --format '{{.Names}}' | grep -qx "$name"; then echo "already running"; exit 0; fi
docker rm -f "$name" >/dev/null 2>&1 || true
docker run --rm -d --name "$name" --network host --cpus 3 --memory 7g \
  -v "$HOME/sprint-ws3-data/llama:/l:ro" -v "$HOME/sprint-models:/m:ro" rust:1-bookworm \
  /l/llama-server -m /m/Qwen3.5-4B-Q4_K_M.gguf --host 127.0.0.1 --port 18110 -t 3 -c 6144 --cache-ram 256 \
  --no-webui --reasoning off --parallel 1 --no-warmup >/dev/null
for i in $(seq 1 90); do
  curl -sf http://127.0.0.1:18110/health >/dev/null 2>&1 && { echo "llama up after ${i}s"; exit 0; }
  sleep 1
done
echo "llama did not come up" >&2; docker logs --tail 20 "$name" >&2; exit 1
