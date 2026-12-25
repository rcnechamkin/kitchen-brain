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

## Enrichment (roadmap phase 2, migration 0018, `src/enrich.rs`)

What Open Food Facts (OFF) and USDA FoodData Central (FDC) say about the products the household
has. Read-only and optional: Kitchen Brain works the same with none of it.

- **Which products.** Only those linked to an item (`item_products`: a Kroger pick). Products
  Kroger merely showed in a search are never looked up.
- **When.** A background loop (`enrich::spawn`, started in `main.rs`) wakes a minute after
  startup and then every five minutes, asks for at most five products, and waits five seconds
  between calls (12 a minute, under both sources' limits). A 429 stops the run for an hour. No
  HTTP route ever waits on the internet: `GET /api/v1/products/{gtin}` reads the cache only.
  Offline, nothing happens and the facts are simply absent.
- **Switches.** **Off by default.** Nothing leaves the house unless `ENRICHMENT=on` is set (also
  `1`, `true`, `yes`); unset or anything else is off. FDC is additionally off
  unless `FDC_API_KEY` is set (a free key from api.nal.usda.gov; sent in the `X-Api-Key`
  header, never in a URL, never logged). FDC is only asked for products OFF has no entry or no
  ingredients for.
- **What is sent out** (only with `ENRICHMENT=on`). One product barcode per request, nothing else:
  - To `world.openfoodfacts.org` (HTTPS, no key): `GET /api/v2/product/<13-digit code>.json?fields=<fixed field list>`.
  - Only with `FDC_API_KEY` set, and only for products OFF lacks, to `api.nal.usda.gov`:
    `GET /fdc/v1/foods/search?query=<GTIN-14>&dataType=Branded&pageSize=5`, with the key in an
    `X-Api-Key` header.
  - Headers: `User-Agent: KitchenBrain/<version> (self-hosted household pantry; barcode lookups only)`
    plus the HTTP client's standard `Accept` and `Host`. No cookies, no household name, no item names,
    quantities or list contents. Redirects are not followed.
  - Both sites can still see this server's IP address and which barcodes it asks about over time. A barcode
    list is in effect a shopping list, which is why this is opt-in.
- **`product_facts`.** One row per (product, source): `status` (`found`, `not_found`, `error`),
  `source_id` (OFF code, FDC id), `license`, `fetched_at`, `expires_at`, `attempts`, `facts`
  (JSON, only the fields the source returned). TTLs: OFF 90 days found / 14 days a miss; FDC 180
  / 30. A failed fetch retries after 1 h, 2 h, 4 h ... at most a week, and never overwrites facts
  already held (a source going quiet loses nothing).
- **Unknown, not made up.** A field the source didn't return is absent and the API says
  `"unknown": true`. An empty OFF allergen list is stored as unknown, not "free of": OFF leaves
  it empty when nobody filled it in. FDC has no allergen field, so FDC never says anything about
  allergens. No value is derived from another (the only conversions: OFF sodium grams to
  milligrams, and numbers rounded to three decimals).
- **Pictures.** `imageUrl` is kept as plain text. It is never fetched or shown: the page's CSP
  is `img-src 'self'`. If a screen ever wants the picture, it needs a proxy like
  `/kroger/img/{id}` (and the owner's say-so).
- **Licenses.** OFF is ODbL (attribution; the sources' contents DbCL): `enrichment.attribution`
  carries the sentence a screen showing OFF facts must show. FDC is CC0.

`GET /api/v1/products/{gtin}` gains `enrichment`:

| Key | What |
|---|---|
| `sources` | each cached row: source, status, sourceId, license, fetchedAt, refetchAfter |
| `ingredients`, `allergens`, `mayContain`, `packageSize`, `nutritionPer100g`, `serving`, `imageUrl` | `{unknown, display, values[]}`: `display` is the first source with it (FDC before OFF), `values` lists every source's value with source, sourceId, fetchedAt, license |
| `nutritionPer100g.conflicts` | nutrients whose values differ by more than 15% between sources |
| `reconciled` | `name`, `brand`, `size`: see below |
| `conflicts` | `brand`, `size` and `nutritionPer100g` when sources disagree (a differing name is only shown on `reconciled.name.conflict`: every source words names differently) |
| `attribution` | the licence sentences to show |

Nutrition per 100 g (or 100 ml), keys: `energyKcal`, `fatG`, `saturatedFatG`, `carbohydratesG`,
`sugarsG`, `fiberG`, `proteinG`, `sodiumMg`.

## Reconciliation (`src/reconcile.rs`)

When Kroger, OFF and FDC disagree on a name, brand or package size, each value is kept with its
source and a confidence, one is picked to display by a fixed rule, and the disagreement is
reported. The same claims always give the same answer, in whatever order they arrive.

- Confidence = a source prior plus 0.05 for each other source that agrees, capped at 0.99. The
  priors are an assumption, not a measurement: Kroger 0.90 (the very product the store sells),
  FDC 0.85 (manufacturer label data), OFF 0.60 (community edited).
- Display = highest confidence; a tie goes to the higher prior, then the source name, then the
  text.
- Sizes agree when they parse to the same quantity within 2% ("64 fl oz" = "1.89 L" = "1/2 gal" x
  4). A bare "oz" counts as weight or fluid (a 32 oz carton of broth is fluid), so it matches
  grams or millilitres within 8%. Brands agree when one contains the other; names when 60% of the
  shorter one's words are in the other.
- Verified on real data: FDC says a broth has 4 kcal per 100 g, OFF says 10, and `conflicts` says
  so.

## Dietary exclusions and substitutions (migration 0019, `src/diet.rs`, `src/substitutes.rs`)

- `GET/PUT /api/v1/household/diet`: `{exclude: [terms], allowUnverified}`. Default: no exclusions,
  `allowUnverified` false. PUT replaces the whole list (2-40 characters each, at most 30,
  lower-cased). Known allergen words map to OFF's allergen keys (milk/dairy/lactose, eggs, peanuts,
  nuts, soy, gluten/wheat, fish, shellfish, sesame, mustard, celery, lupin, sulphites); any other
  word is matched in the ingredients and the name. "May contain" counts. Plant milks ("oat milk")
  are not dairy.
- A product with exclusions set is checked from what is known: allergen tags, ingredient text,
  its name. If none of the first two is known it is `unverified`, and only offered when
  `allowUnverified` is on (then last, flagged).
- `GET /api/v1/kroger/substitutes/{item}?limit=` (Kroger on, store picked): when the picked
  product is out, the best other products at the store, with `needed` saying whether it is out.
  Ranking, in order: checked before unchecked, same kind of thing, package size (same, close,
  different, unknown; more than double is left out), brand (only when the item means one product:
  its brand, then brands the household has picked before; "any brand" has none), price (sale
  counts), Kroger's order. `leftOut` says why each product was dropped. It only suggests: nothing
  is added to a cart or picked for you.
- Gap, on purpose: Send to cart's "any brand" pick (`kroger::cheapest`) does not read the
  exclusions yet. See the report.

## Costco and Target (decision, 2026-12-18)

No scraping and no unofficial API calls: the research found only unofficial paths (Costco's
internal GraphQL, Target's RedSky and order-history API) that need the household's retailer
logins and whose terms forbid bots. Not built. What is built needs nothing from them:

- `PUT /api/v1/products/{gtin}/ids {source, rawId}` confirms by hand which product a
  `costco_item`, `target_tcin`, `target_dpci` or `receipt_code` is. Idempotent; an id already
  matched elsewhere is a 409 and never moves; an unseen GTIN gets a bare product.
- `POST /api/v1/products/{gtin}/prices {store, cents, package?}` notes a price from a shelf or
  receipt (`product_prices`, integer cents, newest per store shown as `prices` on the product).
  The same note within ten minutes is one note.
- Receipt import (the real source of Costco and Target prices) is the receipts workstream's.

## Not done yet

- Receipts are phase 4 and later.
- No screen shows any of this yet.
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

Migrations 18 and 19 (enrichment, exclusions and prices) roll back the same way, before 15:

```sql
DROP TABLE product_facts; DELETE FROM _sqlx_migrations WHERE version = 18;
DROP TABLE product_prices, diet_exclusions, diet_settings; DELETE FROM _sqlx_migrations WHERE version = 19;
```
