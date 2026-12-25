# Receipts and buying rhythm

Kitchen Brain's inventory is coarse on purpose (UNKNOWN, STOCKED, LOW, OUT) and nobody logs
consumption. Tick-offs capture only some of what is bought (roadmap V6: 37 BOUGHT events in nine
weeks). A receipt is a second, more complete record of the same thing, so it feeds the same
BOUGHT events, and the "Due" rhythm numbers get better without anyone doing anything new.

Status of the claims in this file: **VERIFIED** = tested here (`tests/receipts.rs`, the unit tests in
`src/receipts.rs` and `src/replenish.rs`); **ASSUMED** = taken from documentation or reasoning, not
yet checked against a real capture; **ESTIMATED** = a judgement.

## 1. Where the text comes from: what to build, what not yet

| Approach | Accuracy | Privacy | Effort | Verdict |
|---|---|---|---|---|
| **(a) Structured sources**: Kroger/Fred Meyer purchase history (JSON), emailed e-receipts | Exact: UPC, quantity, price paid, no reading errors | Nothing leaves the house; the household exports its own data | A parser per format | **Build now** |
| **(b1) Photo OCR, local tesseract** | ESTIMATED poor to fair on thermal paper (faded, curved, abbreviated names) without preprocessing; names come out as register abbreviations anyway | Local | A preprocessing pipeline and a lot of tuning | Later, only as a transcriber into the same text pipeline |
| **(b2) Photo, local vision model** | ESTIMATED better than tesseract on layout; unmeasured here (needs a GPU box and a test set of real receipts) | Local | A model service to run and keep | Later, same role |
| **(b3) Photo, Claude vision** | ESTIMATED best at reading; still produces abbreviations | **A household image goes to the cloud**: only with the owner's explicit consent for each use | A small client | Not built. If ever, as an opt-in transcriber whose text enters the pipeline below, never a source of truth |
| **(c) Deterministic line parsing** | Exact on what it recognises; skips what it does not | Local | Done (`receipts::parse_text`) | **Build now**: it is the pipeline's front door for (a) and for any later OCR |

**Recommendation.** Structured first, deterministic parsing for everything that is text, and keep a
single door (`POST /api/v1/receipts` with `text` or `json`) so that a later OCR step only has to
produce text. A model is never the matcher: whatever reads the receipt, a line becomes a purchase
only through the rules in section 3.

Email receipts: roadmap V5 found none from Fred Meyer, Costco, Target, Whole Foods or Natural
Grocers in one inbox. The text parser reads what an e-receipt or a pasted receipt looks like
(`description  price  flag`, optional UPC, `2 @ 3.49`, weight lines, totals) so the household
can paste one when they have it; no mailbox is read.

### What the structured source looks like (ASSUMED)

The roadmap's V10 (one real Fred Meyer "My Purchases" capture) has not happened, so the **envelope
of the Kroger purchase-history JSON is assumed**. What is documented (Kroger Products API, used by
`kroger.rs` and `products.rs`): a 13-digit `upc` whose check digit is dropped, prices as dollar
decimals, `size`. The parser (`receipts::parse_kroger`) accepts a receipt, an array of them, or
either wrapped in `{"data": ...}`, and looks each field up under the likely names (`receiptId` /
`transactionId`, `transactionTime` / `purchaseDate`, `items` / `lineItems`, `description`, `upc`,
`quantity`, `extendedPrice` / `paidPrice` / `price`, `size`). What it does not find stays missing:
no date means a request for `purchasedAt`, never a guess. When V10 gives the real shape, adjust the
name lists in that one function and the fixture. The fixtures under `tests/fixtures/receipts/` are
**synthetic** (made-up stores, receipts and ids; product codes are public Kroger/Open Food Facts
codes already used in `tests/products.rs`); `fixtures/` (the household's own captures) is never read.

## 2. Pipeline

```
POST /api/v1/receipts  {text | json, retailer?, purchasedAt?}
  parse        retailer, receipt id, date/time, lines (name, qty, size, price in cents, code)
  dedupe       same retailer + id, or same content when either copy has no id  -> nothing written
  per line:
    code       products::normalize (Kroger upc -> GTIN-14; Costco item / Target DPCI stay unconfirmed / store ids)
    match      a person's earlier answer (gtin, code, printed name)           -> item
               a GTIN linked to exactly one item (item_products)               -> item
               the name is exactly an item's name or plural                    -> item
               anything else, or evidence that disagrees                       -> pending (review queue)
    certain    store::bought_from_receipt  -> BOUGHT at the receipt's time, or "covered" (see 3)
  register     the raw codes into product_ids (products::register), best effort
GET  /api/v1/receipts/review            what waits for a person (candidates are suggestions)
POST /api/v1/receipts/lines/{id}/confirm {itemId, remember?=false}  (remember=true saves the GTIN / code / name answers; the phone sends it only when ticked)
GET  /api/v1/receipts/aliases            the saved answers, each with its item
DELETE /api/v1/receipts/aliases?kind=&key=   forget one (logged purchases stay; the next receipt asks again)
POST /api/v1/receipts/lines/{id}/ignore  {remember?=false}
GET  /api/v1/receipts[/{id}]            history
GET  /api/v1/replenish[?suggest=true]   buying rhythm (section 4)
```

All new code is in `src/receipts.rs` and `src/replenish.rs`. It calls `products.rs` (`normalize`,
`register`, the `item_products` read) and does not restructure it. The one inventory write is a
small function in `store.rs` (`bought_from_receipt`), because the inventory rules live only there.

## 3. Rules (each one has a test)

1. **A line is a purchase only on a certain match.** Certain means a person said so before (GTIN, store
   code or printed name, remembered when they confirmed), a GTIN that exactly one item is linked to,
   or a name that is exactly an item's name or its plural ("BANANAS" is Banana; size and code are
   taken out first). A GTIN and a name that point at different items, or a GTIN shared by several
   items, is a question, not a vote. Candidates in the review screen are only the items all of whose
   words are in the line.
2. **Uncertain changes nothing.** A pending line writes no event, moves no stock state and touches no
   list (tested by comparing every row of `items`, `item_events` and `list_entries` before and after).
3. **Same receipt twice changes nothing.** Key = retailer + the receipt's own id, else a content hash of
   retailer, day and lines. A copy with no id still matches an earlier copy with one (and the
   reverse); two receipts that both carry different ids are two receipts. Concurrent posts of the
   same receipt make one.
4. **Receipt against tick-off.** A BOUGHT that a person logged (list tick-off, Pantry "Bought", voice,
   the assistant: any source but `receipt`) **within 24 hours either side of the receipt's time** is
   the same purchase: the receipt line is `covered` (it points at that event) and adds nothing.
   A date-only receipt is placed at noon Pacific so the same-day trip is always inside. 24 h is
   `store::RECEIPT_WINDOW`; the edge is tested (23 h 55 m inside, 24 h 01 m outside). The existing
   10-minute correction rules are untouched: they are about changing one's mind, and a receipt is
   not a change of mind.
5. **One purchase per item per receipt**, however many lines or units. Quantities and prices are
   stored (integer cents) as the record only; nothing computes stock from them.
6. **A receipt is history at its own time.** The BOUGHT event is written with the receipt's time, not
   the ingestion time. If the item has a newer event (say a run-out said since), the receipt goes
   into the history only and the stock state stays as it is; otherwise the item is STOCKED and its
   unbought list lines go, exactly like a tick-off.
7. **Never in the future, never without a date.** A receipt dated more than a day ahead, or with no
   date anywhere, is refused and the caller sends `purchasedAt`.
8. **Confirming is remembered by default.** Confirm saves the line's GTIN, code and printed name for the
   item (`receipt_aliases`), settles every other waiting line with the same ones, and the next
   receipt with that line is certain. Ignore can be remembered too ("BAG FEE"). Both are plain rows
   that can be deleted by hand.

### Known gaps

- **Tick-off after receipt** (closed in sprint 2). A tick-off (and the Pantry's "Bought") whose item's newest event is a
  receipt BOUGHT inside `RECEIPT_WINDOW` adds nothing (`store::receipt_has_it`); a receipt ticks the list line instead of
  deleting it, so either order is one purchase. Un-ticking never deletes a receipt's BOUGHT.
- A wrong "remember" logs wrong purchases silently on later receipts. So nothing is remembered unless
  the person ticks "Remember this next time" (API default false), and "Saved answers" on the review screen
  lists each one with a Forget button (`DELETE /receipts/aliases`). Forgetting does not undo purchases
  already logged; there is still no undo for those.
- Name matching sees only exact names and plurals. Register abbreviations ("KRO PAPER TWL") wait for
  a person once, then are remembered. Brand-qualified lines ("OATLY OAT MILK") wait too: that is
  what GTIN links (a Kroger pick of the product) are for.

## 4. Buying rhythm and Tonight

`GET /api/v1/replenish` is built on `store::stats` (so on the same `item_events` that the Due rule
reads, receipts included): per item with at least three purchases, the **usual gap in days** (the
median of the last five gaps), **how sure** (`high` six or more purchases with gaps within 35% of
the usual; `medium` four or more within 75%; else `low`, "a guess"), where it is (`due` is exactly
the existing rule; `soon` 0.7 to 0.9 of the gap; `later`; `quiet` past three gaps, probably not
bought any more) and `suggest` (due, and not Out or Low, so not already on a list). The sentence is
"Usually every ~14 days (fairly sure)". Nothing here says how much is left: only how long it has been.

**Tonight tie-breaker.** `recipes::rank_with` adds one key to the ranking, after
missing, check and low and before "longest since made": the number of **Have** lines whose item is
*shaky*. An item is shaky when it is STOCKED, has four or more purchases at a steady rhythm
(spread within the usual gap) and it has been 1.5 usual gaps or more since it was bought or someone
said we have it. The thinking: a Have from yesterday is more believable than a Have that, by its
own rhythm, should have run out a month ago. It never moves a recipe past one that needs fewer
things, and with no history it is the old order exactly. Before/after on synthetic data is in
`tests/receipts.rs` (the report quotes it). It is wired into Tonight, `GET /recipes/makeable` and
the voice "what can we make" through `ranked_recipes` in `lib.rs`.

## 5. Review screen

Kitchen sheet -> "Receipts to check (N)" (only when something waits). One line at a time: what the
receipt printed (name, size, price, store, day), one button per suggested item, "Not an item" and
"Skip". Same sheet, row and hairline conventions as the rest of the app; no new element types, no
inline styles, no network beyond `/api/v1`. A receipt can also be photographed from the phone: see section 7.

## 6. Migrations

`0020_receipts.sql`: `receipt` as an `item_events.source`, `receipts`, `receipt_lines` (with its
rollback notes). `0021_receipt_aliases.sql`: what a person confirmed.

## 7. Photos (sprint 2)

Photograph -> `PUT /api/v1/receipts/scans/{uuid}` -> preprocess, tesseract (local, no network), `parse_text` -> a proposal
-> a person checks it (each line: the match, another item, a new item, or ignore; store and day are required) -> confirm
-> purchases through the same rules as text (`format = photo`, ticks the list, price history), with **undo**
(`POST /receipts/{id}/undo`). The full contract is `docs/receipts-photo-api.md`.

- OCR noise is repaired in the parser, not guessed: digit confusables inside price/date tokens (`O`->0, `l`->1, `@`->0,
  `2626` -> `2026`), a comma decimal, a glued flag (`3.49F`), edge marks (`|`, `!`, `{`) and a lone mark at the line start.
  Dates need a year; month names work; a date printed beside "exp", "valid thru", "return by" is never the purchase date
  (rev2 L8); a shop name that is none of the known chains is offered as a guess (`checks.store = "guess"`).
- A brand or description printed on the line above an item joins it ("ORGANIC VALLEY / WHOLE MILK 1 GAL"), so it does not
  match "Milk" by name alone.
- The model step is optional (`RECEIPT_MODEL`), asks the kern-jobs runner (`receipt_extract`) and may fill a missing store,
  date or total and add a line the parser missed, but only when the OCR text shows it (words found, price a printed price,
  arithmetic holds); a repaired name is only a suggestion; a model-made match is never certain. Absent, slow, failing or
  wrong = the deterministic reading, unchanged.
- **Retention**: see AGENTS.md; the photo is deleted when the receipt is confirmed or the scan discarded.
- Migrations: `0033_receipt_scans.sql` (scans, the `photo` format, `receipt_lines.entry_id`), `0034_price_observations.sql`
  (prices, `receipts.day`).
- **Preprocessing** (`RECEIPT_PREPROCESS`): `light` (default) scales to about 1400-2600 px wide, stretches contrast and deskews
  without binarising; `full` also binarises (adaptive threshold); `off` sends the photo as is. On the 37 degraded synthetic
  photos (deterministic arm, line F1): light 0.60, off 0.50, full 0.42; median time 2.4 s, 0.2 s, 1.9 s (G9, 2 threads).
  Synthetic renders are not real phone photos: re-measure on real receipts before trusting these.
