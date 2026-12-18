# Synthetic receipt photo set (WS3, sprint 2)

37 made-up receipts used to measure photo -> text -> lines -> catalog matches. **Everything here is synthetic**: stores
and branch numbers, receipt ids, member numbers, items, prices and dates (Nov 20 - Dec 17, 2026) are invented; no household
receipt, photo or `fixtures/` data was read or used. The set may be copied and published freely.

| style | ids | what it imitates |
|---|---|---|
| Fred Meyer / Kroger | fm-01 .. fm-12 | TC# ids, weight lines (`1.62 lb @ 0.59/lb`), `2 @ 4.29` quantity lines, F/T tax flags, SAVINGS and coupon lines, bag fee, fuel points, a leading promo with an expiry date (the L8 first-date-token trap), `RETURN BY` dates, multi-line names, abbreviations (`KRO PAPER TWL`, `SIG SEL OAT MLK`), a brand-qualified line with a UPC |
| Costco | co-01 .. co-09 | `Whse: Trn: Reg: Seq:` id, `E` flag, 5-7 digit item numbers, instant savings as `/itemno  3.00-`, 24-hour time, member number, long total block, an un-itemised coupon |
| Target | tg-01 .. tg-08 | DPCI codes (`073-01-0123`), PLU codes, Circle offers and REDcard 5% as negative lines, `Order #` id, `RETURN BY`; tg-02 prints the tender as `REDCARD DEBIT` on purpose (a tender line that starts with a word the parser does not know) |
| Farmers' market / small shop | mk-01 .. mk-08 | no codes, mixed-case short names, dollars-only prices (`$7`, mk-02), a spelled-out date (`Dec 12, 2026`, mk-03), cash/change, no tax, a bakery, a butcher with weights, a roaster, a natural grocer with a `Trans:` id |

## Files

- `sources/<id>.txt` the printed receipt as monospace text (34-42 columns).
- `<id>.gold.json` the labels: `retailer`, `purchasedAt`, `time`, `receiptId`, `subtotalCents`, `totalCents`, `savingsCents`,
  `arithmeticOff`, `notItems` (price-bearing lines that are not items: savings, subtotal, tax, total, tender, fees) and `lines`
  `{name, qty, size, priceCents (line total after quantity), code, item, itemCertain}`.
  `item` is the catalog item the line certainly is (or null when it is not a catalog item); `itemCertain` is true only when
  an exact item name or its plural (after size and code are taken off) is the right deterministic outcome (docs/receipts.md rule 1).
  `name` is the printed product name without code, size and quantity; for a multi-line name it is the whole name.
- `catalog-extra.json` household items the eval database must contain in addition to the seed catalog (migrations/0002).
- `MANIFEST.sha256` hashes of the sources, the gold and the extra list.
- `samples/` four small rendered images used by the Rust pipeline tests.

Gold is written by `tools/receipt-eval/gen-sources.mjs` from one structured description per receipt, so the text and the labels
cannot disagree, and **before any OCR or model was run** (the commit that adds them says so). Receipts with `arithmeticOff: true`
(fm-08, co-05, tg-05) carry a discount that is in the printed total but is not printed as a line.

## Images (not in git, except `samples/`)

`tools/receipt-eval/render/render.mjs` draws each source in a monospace thermal look and degrades it deterministically
(seeded). Every receipt gets `clean` plus one of `photo` (perspective, blur, grain, vignette, shadow), `crumple` (creases by
displacement, shading), `faded` (washed-out thermal paper: missing bands and a washed patch) or `dim` (low light, grain),
chosen in turn within each style, so each style has all four. Images land in `~/sprint-ws3-data/receipt-photos/<profile>/<id>.jpg` on NetBox.

`samples/` holds one image per style with a different profile each (fm-01 photo, co-02 crumple, tg-03 faded, mk-04 dim), all under 120 KB.
