#!/usr/bin/env bash
# Stops and removes the llama-server container and the shim container (run on NetBox). Idempotent.
docker rm -f s2-ws3-llama s2-ws3-shim >/dev/null 2>&1 || true
echo stopped
