# Products (product identity)

Roadmap phase 1. Kitchen Brain now knows *which real product* a thing is, not just the
household's word for it. Nothing in the app changes: lists and the pantry still work on
items ("Oat Milk"). This is groundwork for enrichment (ingredients, allergens, nutrition)
and for receipts.

Nobody scans anything. The barcodes come from what Kitchen Brain is already told: for now,
every product Kroger returns. Receipts, Target and Open Food Facts come later.

## Tables (`migrations/0015_products.sql`)

| Table | One row per | Key |
|---|---|---|
| `products` | real product: brand, name, size, `provenance` (who said so: `kroger` for now) | GTIN-14 |
| `product_ids` | identifier a retailer or database gave us, **raw, exactly as received**: `source`, `raw_id`, `gtin14` (NULL until known), `no_gtin` (why not), `first_seen_at`, `seen_at` | (`source`, `raw_id`) |
| `item_products` | item ↔ product: an item means many products; `how` = `kroger_pick` | (`item_id`, `gtin14`) |

Sources: `kroger_upc13`, `kroger_product_id`, `costco_item`, `target_tcin`, `target_dpci`,
`receipt_code`, `off`.

`no_gtin` says why an id has no GTIN:

- `restricted`: a store-only code (produce PLU, random-weight, in-store, coupon). It's never
  a product.
- `unconfirmed`: a Costco item number, or a receipt code of unknown form. It waits for a
  person to confirm the match.
- `store_id`: Target's TCIN or DPCI. The UPC comes from Target separately.
- `invalid`: malformed.

## Normalizers (`src/products.rs`, one per source, unit-tested)

- **GS1:** `check_digit` and `valid_gtin` (GTIN-8/12/13/14). `gtin14(code)` takes a printed
  code that carries its check digit and left-pads it to 14 digits. Store-only ranges are
  refused: GTIN-13 02x, 04x, 05x, 2xx, 98x, 99x; GTIN-8 starting 0 or 2; indicator 9.
- **`kroger_upc13` / `kroger_product_id`:** Kroger's 13 digits are a `0` and the first 12
  digits of the GTIN-13, with the check digit dropped. So the GTIN-14 is `"0" + upc[1..] +
  check(upc[1..])`. This was checked against Open Food Facts on 2026-12-16:

  | Kroger raw | GTIN-14 | Product | OFF finds GTIN / raw |
  |---|---|---|---|
  | `0001111041550` | `00011110415509` | Fred Meyer 2% milk, gallon | yes / no |
  | `0019064664101` | `00190646641016` | Oatly Original Oatmilk 64 oz | yes / a stray record |
  | `0005100012114` | `00051000121141` | Swanson Chicken Broth 32 oz | yes / no |
  | `0071514151471` | `00715141514711` | Eggland's Best Large White 12 ct | yes / no |

  About one raw Kroger code in ten ends in a valid check digit by chance (for example
  `0001111003850`), so the raw form is never trusted as a GTIN. Zero-padding it would
  mis-key every Fred Meyer product.
- **`costco_item`:** always `unconfirmed`.
- **`target_tcin`, `target_dpci`:** always `store_id`.
- **`receipt_code`:**
  - Reads a printed GTIN with a valid check digit, or a 4-5 digit PLU (`restricted`).
  - 13 digits starting with 0 might be Kroger's form, so they stay `unconfirmed` until a
    real receipt (roadmap V10) settles it.
- **`off`:** a printed GTIN.

## How rows arrive

- **Backfill at startup** (`products::backfill`, called from `main.rs`):
  - Reads the `kroger_products` cache (newest copy of each product, seen when it was
    fetched).
  - Links every item whose Kroger pick is one product.
  - Running it again writes nothing: rows only change when something new is learned.
    `seen_at` only moves forward, `first_seen_at` only back. A known GTIN is never
    replaced, and that includes a person's confirmation.
- **The hook.** `kroger.rs` `keep_products` (every search, every refresh, every any-brand
  look) ends with one call: `crate::products::seen_at_kroger(db, products).await;`
  - It registers each product, its `upc` and its `productId`, in one transaction.
  - A failure is logged and never affects Kroger.
- **Picks.** A trigger on `kroger_choices` (`kroger_choice_links`) links the item to the
  picked product as the pick is saved.
  - Any-brand picks name no product, so they link nothing.
  - A changed pick adds a link and keeps the old one, since the old product is still
    that kind of thing.

The startup log reads like this:
`products: backfill wrote N products, M ids, K item links` and
`products: P products, I raw ids (G with a GTIN), J items mapped`.

## Read-only routes (behind the household key like all of /api/)

- `GET /api/v1/products/{gtin}` takes a GTIN-8, -12, -13 or -14 with its check digit.
  - Add `?source=kroger_upc13` (or any source) to look a product up by a raw id instead.
  - Returns the facts, every raw id pointing at it, and the items that mean it.
  - 422: a malformed code. 404: a code not seen yet, or a store-only code.
- `GET /api/v1/items/{id}/products` returns the products an item means.

## Not done yet

- Enrichment (`product_facts`, Open Food Facts, FDC) is phase 2.
- Receipts and Target are phase 4 and later.
- No screen shows any of this yet.
- There's no person-confirm flow for Costco yet.
- Produce and other store-only codes have no product row, so items like Bananas map to
  nothing.

## Rollback

The tables only add. The image from before this is tagged `pre-products-<timestamp>` on
the G9. Older code doesn't read these tables, but sqlx refuses to start an image that
doesn't know an applied migration. So before running the older image, run:

```sql
DROP TRIGGER kroger_choice_links ON kroger_choices; DROP FUNCTION kroger_choice_link();
DROP TABLE item_products, product_ids, products; DELETE FROM _sqlx_migrations WHERE version = 15;
```
