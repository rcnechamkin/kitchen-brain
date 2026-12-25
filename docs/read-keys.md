# What a `read` key may do

A scoped key with scope `read` (`BRAIN_SCOPED_KEYS`, see `docs/OWNER-STEPS.md`) is for **looking at the household's lists,
stock and recipes**. It is an allow-list (`src/keys.rs`, `is_read_request`): a route that is not in the table below is
refused with `403 {"detail":"this key can only read"}`, so a new GET route is closed to read keys until someone opens it
on purpose. The household key, `write` and `person` keys are not affected.

## Who uses read keys

- **Kern's read calls** (`services/kern-core/src/kitchen.rs` in the Kern repo): `GET /api/v1/inventory?item=`,
  `GET /api/v1/stock`, `GET /api/v1/lists/{list}` (it reads only `name`, `items[].name` and `checked`) and
  `GET /api/v1/recipes/makeable`. Kern's own key must be `write` (it also writes); these four work with a read key too
  (checked against the Kern client's code, and exercised in `tests/keys.rs`).
- **Home Assistant jobs** under `ha/`: vocab build and phrase report (`GET /items`, `GET /lists`), TTS warm-up
  (`GET /stock`, `GET /lists`, `GET /events?limit=5000` for the names only, and the `POST /voice/{list,check,running-low}`
  questions), the sentence sync (`GET /voice/sentences.yaml`).
- A dashboard that only looks.

## The table

| Route (method) | Read key | Why |
|---|---|---|
| `GET /api/v1/lists`, `/lists/{id}`, `/items`, `/stock`, `/inventory`, `/aisles`, `/categories`, `/sets`, `/tonight`, `/replenish`, `/stats`, `/rhythm` | yes | the lists, stock and shapes of use; no one's name |
| `GET /api/v1/recipes`, `/recipes/{id}`, `/recipes/makeable` | yes | recipes and "what can we make" |
| `GET /api/v1/events` | yes, **without `who`** | the history of what happened to which item (names are `""`) |
| `GET /api/v1/lists/{id}` | yes, **without `addedBy` / `checkedBy`** | who put a line on the list is a label for the phones |
| `GET /api/v1/voice/sentences.yaml`, `GET /api/v1/kern` | yes | phrase file and public settings (Kern origin, time zone) |
| `POST /api/v1/voice/list`, `/voice/check`, `/voice/running-low` | yes | read-only questions that are POSTs only because they carry a body |
| `GET /api/v1/export` | **no** | the whole database with who did what |
| `GET /api/v1/receipts`, `/receipts/{id}`, `/receipts/review`, `/receipts/aliases` | **no** | stores, days, totals, what was bought |
| `GET /api/v1/receipts/scans`, `/receipts/scans/{id}`, `/receipts/capture`, `/receipts/items` | **no** | photo scans: the proposal holds printed line text and prices |
| `GET /api/v1/items/{id}/prices`, `/items/{id}/products`, `/products/{code}` | **no** | price history and product identity |
| `GET /api/v1/kroger*`, `/kroger/substitutes/{item}` | **no** | the Kroger account, store and picks |
| `GET /api/v1/household/diet` | **no** | the household's diet |
| `GET /api/v1/shopping` | **no** | who is in a store right now |
| every other method (POST, PUT, PATCH, DELETE) | **no** | read keys never write |

Anything that needs one of the "no" rows uses the household key or a `write` key. If a new consumer needs a route, add it to
`READ_KEY_GET` in `src/keys.rs`, the table above and `tests/keys.rs`.
