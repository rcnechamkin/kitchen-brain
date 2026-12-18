#!/usr/bin/env bash
# Runs ON the G9 (ssh g9 'bash -s' < run-demo.sh). Everything is throwaway and under ~/sprint-s2/ws3. Synthetic data only.
# Needs ~/sprint-s2/ws3/src (the checkout, synced by g9run.sh), ~/sprint-s2/ws3/target (built binary), data/receipt-photos.
set -eu
d=$HOME/sprint-s2/ws3; PHOTO=${PHOTO:-photo/fm-01.jpg}
exec 9>$d/.lock; flock 9
docker rm -f s2ws3-pg s2ws3-kb >/dev/null 2>&1 || true
docker run -d --rm --name s2ws3-pg --network host -e POSTGRES_USER=kitchen -e POSTGRES_PASSWORD=kitchen -e POSTGRES_DB=kitchen -e PGPORT=35433 --tmpfs /var/lib/postgresql/data:rw,size=512m postgres:17 >/dev/null
for i in $(seq 1 40); do docker exec s2ws3-pg pg_isready -p 35433 -U kitchen -d kitchen >/dev/null 2>&1 && break; sleep 1; done
# web build
docker run --rm -v $d/src:/src -w /src/web node:22-bookworm bash -c 'npm ci --no-audit --no-fund >/dev/null 2>&1 && npm run build 2>&1 | tail -2'
# server (tesseract inside; the binary was built by cargo build in the shared target volume)
mkdir -p $d/data/demo-img; rm -rf $d/data/demo-img/*
docker run -d --rm --name s2ws3-kb --network host -v $d/target:/work/target:ro -v $d/src:/src:ro -v $d/data/demo-img:/img \
  -e DATABASE_URL=postgres://kitchen:kitchen@127.0.0.1:35433/kitchen -e PORT=18600 -e WEB_DIR=/src/web/dist -e RECEIPT_IMAGE_DIR=/img \
  rust:1-bookworm bash -c 'apt-get update -qq >/dev/null; apt-get install -y -qq --no-install-recommends tesseract-ocr tesseract-ocr-eng >/dev/null 2>&1; exec /work/target/debug/kitchen-brain' >/dev/null
for i in $(seq 1 90); do curl -sf http://127.0.0.1:18600/api/v1/lists >/dev/null 2>&1 && { echo "kb up ${i}s"; break; }; sleep 1; done
mkdir -p $d/data/pw $d/data/demo-out $d/data/pwnode
docker run --rm --network host -e PLAYWRIGHT_BROWSERS_PATH=/data/pw -v $d/data:/data -v $d/src/tools/receipt-eval/demo:/demo -w /data/pwnode node:22-bookworm bash -c \
  "npx playwright install-deps chromium >/dev/null 2>&1; [ -d node_modules/playwright ] || { npm init -y >/dev/null; npm i playwright@1.65.0 --no-audit --no-fund >/dev/null 2>&1; npx playwright install --with-deps chromium >/dev/null 2>&1; }; cp /demo/demo.mjs . && node demo.mjs http://127.0.0.1:18600 /data/receipt-photos/$PHOTO /data/demo-out"
docker logs s2ws3-kb 2>&1 | tail -5 | cut -c1-200
docker rm -f s2ws3-kb s2ws3-pg >/dev/null 2>&1 || true
