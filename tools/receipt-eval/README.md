# Receipt evaluation tools (WS3)

Nothing here runs on the PC. Use NetBox (`ssh netbox`), always under `flock ~/sprint/.lock` for anything heavy, data under `~/sprint-ws3-data`.

## 1. The set
`tests/fixtures/receipt-photos/` (see its README): 37 synthetic receipts, sources + gold. Regenerate with
`node tools/receipt-eval/gen-sources.mjs <outDir>` (node:22-bookworm image); the output is byte-identical (see `MANIFEST.sha256`).

## 2. Render images (clean + one degraded profile each)
```
# on NetBox, from a dir containing tools/receipt-eval/render and tests/fixtures/receipt-photos/sources (e.g. ~/sprint-ws3-data/rt)
flock ~/sprint/.lock docker run --rm -e PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
  -v ~/sprint-ws3-data/rt:/rt -v ~/sprint-ws3-data/receipt-photos:/out -w /rt/tools/receipt-eval/render \
  mcr.microsoft.com/playwright:v1.65.0-noble bash -c \
  "npm init -y && npm i playwright@1.65.0 && node render.mjs /rt/tests/fixtures/receipt-photos/sources /out"      # add --all for every profile
```
Uses the Playwright image that is already on NetBox (no pull, no volume). Output: `/out/<profile>/<id>.jpg` and `profiles-used.json`
(the seeded parameters actually used). Profiles and their parameter ranges are the `PROFILES` table in `render/render.mjs`.
The image is `<id>.jpg` in `clean/` and in exactly one of `photo/ crumple/ faded/ dim/`.

## 3. Harness output (written by the Rust harness `tests/receipt_eval.rs`)
One file per image, `<id>@<profile>.json`, in a results dir per arm (`det`, `model`):
```
{ "id": "fm-01", "profile": "photo", "arm": "det", "ocrText": "...", "retailer": "fred_meyer"|null, "purchasedAt": "2026-12-14"|null,
  "time": "17:42"|null, "totalCents": 3410|null, "subtotalCents": 3329|null,
  "lines": [ { "raw": "...", "name": "BANANAS", "quantity": 1, "size": "1.62 lb", "priceCents": 96|null, "code": null|"...",
               "item": "Banana"|null, "how": "name"|"gtin"|"alias"|null, "certain": true|false } ],
  "ms": { "preprocess": 12, "ocr": 2100, "parse": 3, "model": null|28000 }, "modelState": "off"|"used"|"failed"|"skipped" }
```
`item` is the catalog item NAME. The eval database holds the seed catalog (migrations/0002) plus `catalog-extra.json`.

## 4. Score
```
node tools/receipt-eval/score.mjs --gold tests/fixtures/receipt-photos --results <dir/det> [--compare <dir/model>] [--md out.md] [--json out.json]
node tools/receipt-eval/score.mjs --selftest
```
Reports, overall and per profile / store style / degraded-only: store, date, time and total accuracy; line precision, recall, F1
(alignment rule in the file header); exact-name rate; quantity, size and code accuracy on aligned lines; how many lines the
pipeline called `certain`, how many of those are WRONG ("wrong auto-applied candidates", also counted when the line itself is
invented), the certain recall against gold lines with `itemCertain`, lines left for review; median and p90 time per receipt
(preprocess+ocr+parse+model). `--compare` adds a delta table between the two arms.
