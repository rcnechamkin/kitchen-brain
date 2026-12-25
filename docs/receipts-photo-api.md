# Photo receipts: API contract (WS3, sprint 2)

Status: this file is the contract the server (`src/scan.rs`, `src/receipts.rs`) and the phone app
(`web/src/scan*.ts`) are built against. The server may add fields; the phone ignores unknown ones.
All routes need the API key like every `/api/` route. Money is integer cents. Dates are the household's
local day (`KB_TZ`) as `YYYY-MM-DD`.

## Capability

`GET /api/v1/receipts/capture` -> `{ "enabled": true|false, "reason": null | "no tesseract" | "no image folder", "maxBytes": 12582912 }`
The phone shows "Scan a receipt" only when `enabled` (it also hides it when the call fails offline, but keeps any
photo already queued on the phone).

## Upload (idempotent: the id is made on the phone when the photo is taken)

`PUT /api/v1/receipts/scans/{uuid}`   body = the image bytes, `Content-Type: image/jpeg | image/png | image/webp`
-> `202 { "id", "state": "queued" }`   (the same id again: `200` and the current view; nothing is read twice)
Errors: `413` too big, `415` not a picture the server can read, `503 {detail}` capture is off.
The phone downscales to at most 2000 px on the long side and re-encodes JPEG (quality about 0.85) before upload.

## Progress and result

`GET /api/v1/receipts/scans/{id}` -> View, `GET /api/v1/receipts/scans` -> `{ "scans": [View] }` (open ones, newest first).

```
View = {
  "id": uuid,
  "state": "queued" | "reading" | "extracting" | "ready" | "failed" | "confirmed" | "discarded",
  "step": "Waiting" | "Reading the photo" | "Sorting the lines" | "Ready to check" | "Couldn't read it",   // words for the phone
  "createdAt": iso, "error": null | "short sentence for a person",
  "receiptId": null | uuid,           // set once confirmed
  "proposal": null | Proposal         // present when state is ready (or confirmed)
}
Proposal = {
  "retailer": "fred_meyer" | "costco" | "target" | other snake_case | null,
  "purchasedAt": "2026-12-14" | null,           // null = could not be read: the person must give it
  "time": "17:42" | null,
  "totalCents": int | null, "subtotalCents": int | null,
  "sumCents": int,                              // sum of the line prices read
  "checks": { "store": "ok" | "missing", "date": "ok" | "missing" | "odd", "arithmetic": "ok" | "off" | "unknown" },
  "model": "off" | "used" | "failed" | "skipped",   // the optional local model step (see below)
  "sameTrip": null | { "receiptId": uuid, "retailer": str, "purchasedAt": iso, "lines": int },   // looks like one already logged
  "lines": [ Line ]
}
Line = {
  "n": 1,                                       // 1-based, stable; the confirm call refers to it
  "raw": "OATLY OAT MILK 64OZ 5.99 F",         // as read from the photo
  "name": "OATLY OAT MILK", "quantity": 1, "size": "64OZ",
  "priceCents": 599 | null, "code": "0019064664101" | null,
  "item": null | { "id": uuid, "name": "Oat milk", "how": "name" | "gtin" | "alias" },   // the proposed match
  "certain": true | false,                      // true only for the rules in docs/receipts.md section 3 (a person still confirms)
  "candidates": [ { "id": uuid, "name": str } ],  // suggestions when not certain
  "flags": [ "price" | "name" | "arithmetic" | "model" ],   // what to look at; "price": price unreadable or sum off, "model": the name came from the model
  "onList": null | { "list": "Fred Meyer" },    // the matched item is on a shopping list now (confirming ticks it)
  "ignored": false                              // a person said earlier this printed name is not an item (alias)
}
```

## Choose an item

`GET /api/v1/receipts/items?q=oat` -> `{ "items": [ { "id", "name" } ] }` (up to 20, names/plurals/prefixes; empty q = most used).

## Confirm (this is the only call that changes stock)

`POST /api/v1/receipts/scans/{id}/confirm`
```
{ "retailer": "fred_meyer", "purchasedAt": "2026-12-14", "time": "17:42" | null, "totalCents": int | null,
  "lines": [
    { "n": 1, "action": "item", "itemId": uuid, "name"?: str, "quantity"?: int, "priceCents"?: int | null, "remember"?: bool },
    { "n": 2, "action": "ignore", "remember"?: bool },
    { "n": 3, "action": "new", "itemName": "Oat milk", "name"?, "quantity"?, "priceCents"? }
  ] }
```
Every line of the proposal must be answered or left out (left out = ignored, nothing remembered).
-> `200 { "receiptId", "duplicate": false, "counts": { "bought", "covered", "ignored", "created" }, "ticked": ["Milk"], "stocked": ["Milk","Eggs"],
        "lines": [ { "n", "status": "bought" | "covered" | "ignored", "item": { id, name } | null } ] }`
`covered` = a purchase of that item was already logged within a day (a tick-off, a Pantry "Bought", or the same trip
read from another source): no second purchase. Confirming a scan twice returns the first answer (`duplicate: true`).
Errors: `422 {detail}` (no store or date, a date in the future, unknown item), `404`, `409` already discarded.

## Undo

`POST /api/v1/receipts/{receiptId}/undo` -> `{ "undone": true, "counts": { "bought": n } }`
Takes back what that receipt did: its purchases leave the history, items go back to their earlier state, list lines it
ticked are unticked, prices it recorded are dropped, the aliases its "Remember this next time" created are deleted (only
those; an alias that already existed stays), the receipt is deleted and its scan is back to `ready` so it can be checked
again (the photo and the raw OCR text are gone by then; the proposal stays). Allowed for any receipt.

When two receipts are the same trip (the photo logged the purchases, the Kroger export of that trip was "covered" by them),
the purchase stays while either receipt is there; the list line it ticked is handed to the other receipt, and undoing the
last one takes the purchase back too (no BOUGHT event, the line unticked, the stock state as it was).

`POST /api/v1/receipts/scans/{id}/discard` -> `{ "discarded": true }` (the photo and the reading are deleted at once).

## Prices

`GET /api/v1/items/{id}/prices` -> `{ "prices": [ { "retailer", "day", "cents", "quantity", "size" } ] }` newest first (integer cents; the line total as printed,
`quantity` as read). Written only when a receipt is confirmed or ingested with a certain match; never invented.

## The optional model step (server side only, the phone never sees it)

If `KERN_JOBS_URL` is set the server may send the OCR text to the local job runner (`receipt_extract`, see RULES2) and
use its answer only after validating every field. `proposal.model` says what happened (`used`, `skipped`, `off`, or
`failed` for every way the runner did not help). Without the runner everything above works the same, and so it does
whenever the runner cannot help. The client asks once per scan and never retries; the reason goes to the server log only:

- 422 `no_approved_model` (no local model approved for receipts): nothing to wait for, `model = failed`, deterministic reading.
- 503 queue full, 401 wrong token, unreachable, 5xx: same.
- The job paused for a voice turn (`suspended`) or held by the runner (`waiting`: voice, window, backoff, memory,
  model_verifying, draining) is waited for only within `RECEIPT_MODEL_WAIT_SECS`, then cancelled; the reason is logged as a hold.
- A queued job whose wait reason is `no_approved_model` or `model_unhealthy` stops the wait at once and is cancelled.
- Only `done` with a result object is an answer, and even that is checked line by line. The wire contract is pinned by
  `tests/jobs_contract.rs` against kern-jobs' own `job_view.json` (vendored, `tests/contract/kern-jobs/SOURCE.md`).

## Retention (decided)

The photo is stored only on the Kitchen Brain volume (`RECEIPT_IMAGE_DIR`, files 0600). It is deleted when the scan is
confirmed or discarded; an unconfirmed scan's photo and reading are deleted after 7 days (failed: 1 day). The raw OCR text
(store address, loyalty and card digits) is deleted with the photo when the scan is confirmed; the proposal (lines, matches,
prices) is kept because undo needs it. The stored photo has no EXIF/GPS/XMP or PNG text chunks: the server removes them on
upload (no re-encode), whatever client sent it. No photo ever leaves the house.

## Limits and crashes

A picture longer than 12:1, or one that would be more than 30 megapixels (or 20,000 px on a side) after it is scaled to
1400-2600 px wide, is refused with a sentence ("Couldn't read that photo"); the size is checked from the header, before
anything is allocated. Photos are read one at a time. If the server dies while reading a scan, it is started again at the
next boot, at most 3 tries in all (`receipt_scans.attempts`); after that it is marked failed ("set aside; discard it and
take it again") and stays in the list until discarded. A scan discarded while it is being read stays discarded.
