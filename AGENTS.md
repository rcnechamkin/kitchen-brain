# Kitchen Brain: rules for coding agents

Kitchen Brain is the household grocery and non-perishables inventory. Someone
says or taps "I'm out of X"; X goes on the shopping list and shows as Out in
the Pantry; checking it off in the store marks it stocked. Nobody logs
consumption, scans barcodes or types quantities.

## Languages
- Server: Rust (axum, sqlx, Postgres). No other server languages.
- Phone app: TypeScript, no framework, bundled with esbuild. Offline-first PWA.
- New code in anything else needs the owner's say-so first.

## Layout
- `src/store.rs`   all SQL and the inventory rules
- `src/lib.rs`     HTTP routes; `src/names.rs` name matching; `src/main.rs` startup
- `src/voice.rs`   spoken replies and the generated phrase file for the speech recognizer
- `src/kroger.rs`  Kroger (Fred Meyer) API: store, aisles, product picks, prices, send to cart,
                   and its own SQL (an exception to "all SQL in store.rs"); see `docs/kroger.md`
- `src/products.rs` product identity: products by GTIN-14, raw retailer ids, item -> products,
                   one normalizer per source, the startup backfill; its own SQL too; see `docs/products.md`
- `src/receipts.rs` receipts: text and Kroger purchase-history JSON -> lines -> certain matches become BOUGHT
                   (through `store::bought_from_receipt`), the rest wait in the review queue; its own SQL; see `docs/receipts.md`
- `src/ocr.rs`     photo -> text: image sniff, preprocess (grayscale, scale, contrast stretch, adaptive threshold, deskew), tesseract
- `src/scan.rs`    photo receipts: `receipt_scans`, the background reading, the proposal a person checks, confirm / undo /
                   discard, retention sweep; see `docs/receipts-photo-api.md`
- `src/jobs.rs`    client of the optional kern-jobs runner (`receipt_extract`) and the validation of everything it says
- `src/replenish.rs` buying rhythm ("usually every ~N days", how sure) from `store::stats`, and the `shaky` set
                   that breaks ties in Tonight's ranking; no quantities
- `src/recipes.rs` recipe lines -> catalog items, "what can we make" ranking, recipe-page import (no model)
- `migrations/`    schema and starting catalog, embedded and run at startup
- `tests/api.rs`   end-to-end tests through the router
- `web/src`, `web/sw`, `web/public`  phone app, service worker, static files
  (`board.ts` Home, `house.ts` lights/plugs/TVs through kern-core, `timers.ts` the speaker's timers, `talk.ts` Gemmy's answer over any place, `palette.ts`
  the colors, `signs.ts` how Home and the list put things (when, how big, who added it); `tonight.ts` the Dinner place; Gemmy: `kern.ts` pairing, sending and streaming, `chats.ts` the kept chats,
  `chat.ts` drawing, `words.ts` what an exchange says, `results.ts` what the server says happened, `panel.ts` the Gemmy tab's
  full-screen pages, `composer.ts` the box, keyboard and scrolling, `me.ts` + `me-api.ts` Settings > Gemmy; `kroger.ts` the Kroger picker, settings
  and Send to cart, `walk.ts` the Kroger store's walking order, `markdown.ts` safe rendering of
  model output, `sse.ts` the stream reader; `web/test` their tests)
- `docs/kern-tab.md` what the Gemmy tab assumes about kern-core (chat, streaming, tokens,
  confirmations, kill switch, settings)
- `ha/`            Home Assistant voice files (they call POST /api/v1/voice/{add,have,bought,low,remove,list}
                   and speak the `speech` field of the reply) and the phrase-sync script
- `docs/`         research notes and the Siri Shortcut how-to (`docs/shortcuts.md`)
- `fixtures/`      private household data for future receipt work; never leaves this machine

## Rules
- The three inventory rules live in `store.rs` and nowhere else:
  listing an item marks it OUT, checking it off marks it STOCKED, "have it"
  removes it from the lists.
- Stock is coarse on purpose: UNKNOWN, STOCKED, LOW, OUT. Never show quantities
  nobody measured. LOW means some is left: it takes the item off the lists and
  the list shows it under "If you're there" (at its usual stores, or at
  every store if it has none). A Pantry tap opens Plenty, Low and Out under the
  row (with "Just bought it" and Edit).
- Changing your mind within 10 minutes (Out, Low or Have, then something else)
  is a correction: the fresh OUT/LOW/HAVE row is deleted before the new state
  is applied (`forget_fresh_mark`). UNKNOWN is only ever an undo.
- Removing an unbought line after 10 minutes means "we have it after all": the
  item goes back to LOW if it was LOW before, else STOCKED with a HAVE row.
- Ticking an item off removes its unticked twin on the other store's list.
- An item's usual stores are a set (`items.usual_list_ids`; empty = any store).
  `usual_list_id` is kept as its first one: where Out, voice and recipes file it.
  A store's view (`GET /api/v1/lists/{id}` `alsoHere`, the app, and voice "what's
  on the Y list") also shows unbought lines on other stores' lists when the item
  sells there (any store, or Y is in its set). They are the real lines: ticking one
  checks it off on its own list (PATCH /entries/{id} `at` = the store it was ticked
  in, for the BOUGHT row and "shopping"); "take X off the Y list" takes such a line
  off. Deleting a store drops it from every set (`delete_list`).
- Ticking with a name (X-Who) marks that person as shopping at that store for
  an hour (`shopping`), shown on the other phone; Clear ends it.
- Who added or ticked a line is `added_by`/`checked_by`, from the X-Who header
  each phone sends. It is a label, not sign-in.
- A new line uses the item's usual quantity (`usual_quantity`, 1-99).
- Sets are saved groups of items (`sets`, `set_items`), added all at once.
- New items get an aisle guessed from the words of known items (`guess_aisle`).
  Moving an item to another aisle by hand teaches it (`aisle_lessons`: the
  name's last two words and last word, newest wins), and lessons come first.
- Aisles are the household's own: add (just before Other), rename, move
  earlier/later, delete (its items go to Other; Undo puts them back). Other
  can't be renamed or deleted. POST /api/v1/aisles, PATCH/DELETE
  /api/v1/aisles/{id}.
- The list's aisle order is learned (`aisle_walk` view): each trip's first-tick
  order, normalized and medianed, blended with the hand-set order as if it
  were two trips. The Pantry keeps the hand-set order.
- Every real stock change writes one row to `item_events` (OUT, BOUGHT, HAVE, LOW).
  Run-out maths (how long it lasts, days without) only looks at OUT and BOUGHT.
  It is append-only history; all frequency and run-out numbers are computed
  from it. Repeated taps and replayed offline changes must not add rows, and
  un-checking an item removes its BOUGHT row (an undo, not a new run-out).
- Removing an unbought line within 10 minutes of listing it is an undo: the OUT
  row is deleted and the state goes back. Later than that, the run-out stands.
- Checking an item off within 10 minutes of listing it is a purchase that was
  never a run-out (typed in at the store): the OUT row is dropped and only
  BOUGHT stays. "Bought" in the Pantry (POST /stock/{id} with BOUGHT) logs a
  purchase with no list involved, and "Have it" in the review logs HAVE even if
  already stocked (it restarts the clock); a repeat within 10 minutes is the
  same one.
- Due: not OUT or LOW, and either a steady rhythm (gaps that hardly vary, and
  0.9 to 3 usual gaps since the last BOUGHT or HAVE) or the run-out cycle says
  so. Fewer than three purchases says nothing.
- Spoken replies are worded so the item name never needs "is" or "are".
- The server writes every sentence the voice assistant says. Home Assistant
  never invents a confirmation.
- The speech recognizer (speech-to-phrase) only knows catalog items. Its phrase
  file is generated at GET /api/v1/voice/sentences.yaml; a cron job on the Home
  Assistant host fetches it every 15 minutes and retrains when it changes.
  New voice sentences must be added in both `src/voice.rs` and
  `ha/custom_sentences/en/kitchen.yaml`. Store names are not in either by
  hand: the phrase file lists the stores from the database (plus "Fred
  Meyers"-style plurals and shopping/grocery), HA's sentences take any words
  as `{shop_list}`, and `named_list` in `lib.rs` matches them loosely; an
  unknown or generic name goes where it would with no store named.
- Speech-to-text on the puck is Parakeet (`ha/parakeet`, a small Wyoming server;
  container `parakeet` on Avrana, 127.0.0.1:10301, ~0.5 s a command). It hears
  any words, so the server matches heard item and store names loosely
  (`names::closest`, voice only; typed names stay exact). speech-to-phrase is
  retired but kept for rollback: its container is stopped, its HA entry
  disabled and its phrase-file cron commented out; restart all three and set
  the "Kern HQ Local" pipeline's speech-to-text back to speech-to-phrase.
- The G9 voice jobs that read Kitchen Brain (`ha/parakeet/vocab-refresh.sh` -> `vocab_build.py`,
  `phrase-report.sh`, `tts-warm.sh`, `kitchen-voice-sync.sh`) find the API key in `ha/kb-key.sh`
  (`KITCHEN_API_KEY`, `BRAIN_API_KEY`, `KB_API_KEY_FILE`, else `BRAIN_API_KEY=` in
  `~/kitchen/kitchen-brain/.env`) and the HA token in `~/.config/ha-ops/token`; both go to the job on
  stdin (`KBKEY=` line), never in arguments. No key = nothing sent. A refused key is exit 2 with an
  ERROR line and the previous output kept, never an empty vocabulary. Tests: `cd ha && python3 -m
  unittest test_kb_jobs` (standard library only, runs anywhere).
- The puck runs custom firmware (`ha/voice-pe`) with a "Hey Jimmy" wake word
  trained on Avrana (`ha/wakeword`). HA's stock firmware update is hidden, since
  it would drop Hey Jimmy; rebuild from `puck.yaml` instead.
- Other programs (Kern's assistant) change stock through one route,
  POST /api/v1/inventory {requestId, action: out|low|have|bought, item or
  itemId, list?, quantity?, create?}, and read it through GET
  /api/v1/inventory?item= (or itemId=). Both need the API key when one is set.
  Each action follows the voice route of the same name. The name must match
  exactly (plural forms allowed); anything looser comes back as
  outcome "ask" with up to five candidates and changes nothing, because a model
  or a program never gets to guess. Only a name that matches nothing at all is
  made, and only with create (out only, with `item`): a near name with create
  is still "ask". Send exactly one of `item` or `itemId` (both or neither is
  400). The request id makes it happen once: the same id again returns the
  first reply with replayed true and adds no history, and that includes "ask"
  and "unknown" replies (answer a question with a new request id); the same id
  with another body is 409. Errors are not remembered. Replies are kept 30
  days (`applied_requests`), after which an id can be used again. Quantity is
  1-99; names are 1-120 characters with no control characters. History rows
  say source `assistant`.
- Kern's other Phase 1 kitchen tools use three more routes, all behind the
  API key: GET /api/v1/lists/{list} (`list` is a list id or a store name,
  matched like a spoken store; `main`, `shopping`, `grocery` = the main store);
  POST /api/v1/lists/{list}/remove {requestId, items: [1-20 names]} takes
  exact names off that list once per request id (same `applied_requests`
  record and replay/409 rules as /inventory; the list is part of the request)
  and answers removed / notOnList / ask (near names, nothing removed) /
  unknown; GET /api/v1/recipes/makeable?hint=&limit= is Tonight's
  deterministic ranking (`recipes::rank`) in a compact shape
  {recipes: [{id, name, status, missing, low, check}], hintMatched, total}.
- The Kern <-> KB contract is `docs/contract/kern-kb.v1.json` (shapes and example requests/replies for the routes above, with auth and
  error cases). `tests/contract.rs` runs every case against the router and fails on any drift; Kern keeps a pinned copy
  (`services/kern-core/tests/contract/`). Changing a route's shape means changing the file, the `CONTRACT_HASH` in both repos' tests,
  and Kern's copy. CI (`.github/workflows/ci.yml`) runs fmt (`rustfmt.toml`: max_width 160), clippy -D warnings, all tests, the web
  typecheck/tests/build and the seed guard on every push to main, sprint/** and rc/**.
- `ops/kb-test/seed.sh` refuses any target but http://127.0.0.1:8611 or
  http://localhost:8611 (`ops/kb-test/seed-guard.test.sh` checks it).
- Short list-less add sentences ("out of X", "we're out of X", "we need X", "I ran out of X") are HA wildcards and
  can be ordinary talk ("out of curiosity"). In `ha/custom_sentences/en/kitchen.yaml` they carry `strict: "yes"`
  and `kitchen_package.yaml` sends it; POST /api/v1/voice/add with `strict` adds only an item the catalog knows,
  else answers "I don't know X yet, so I didn't add it. To add something new, say add X to the list." and writes
  nothing. "add X to the list" forms stay unrestricted. `ha/test_sentences.py` (hassil) guards that every
  list-less add template is strict; `ha/measure_local_share.py` measures the local share on a sanitised phrase list.
- "add eggs and milk to the list" is two items (`names::split_spoken`) unless the whole phrase is a catalog name
  ("half and half"); "undo that" takes back every line added within a second of the newest ("all" in the reply).
- Voice questions change nothing: "do we have X?" (`/voice/check`),
  "what's running low?" (`/voice/running-low`) and "what can we make tonight?"
  (`/voice/tonight`).
- The API key (S-11): when `BRAIN_API_KEY` is set, every `/api/` route needs it
  in `X-API-Key` (compared in constant time). The phones send it from Settings ->
  Household key; a phone without it shows "Needs the key" and keeps its queue.
  Home Assistant sends it from `secrets.yaml` (`kitchen_brain_api_key`) and the
  phrase-sync script from `KITCHEN_API_KEY`. `/healthz` and the app's own files
  stay open. Turning the key on is owner-gated: set it in HA and both phones first.
- "Undo that" (`POST /api/v1/undo-last-add`, voice `/voice/undo`): the newest
  unticked line added in the last 10 minutes comes back off through
  `delete_entry`, so it is an undo (no run-out left behind). No model, no name.
- Recipes are Kitchen Brain's (Mealie is not run). Ingredient lines are kept as
  written; which catalog item a line means is worked out on every read
  (`recipes::read_line`: amounts, units, brackets, "after the comma" and prep words
  dropped; exact names and plurals only, never a single-word guess, so "coconut
  milk" is not Milk; water and ice are never tracked). A line is Have (STOCKED),
  Low, Missing (OUT), Check (UNKNOWN) or untracked (no item, or optional: "to
  taste", "for serving"). "What can we make" (`GET /api/v1/tonight?day=`) ranks
  every recipe: fewest missing, fewest to check, most low things used up, longest
  since it was tonight's pick, A to Z. Deterministic, no model. Tonight's pick is
  one recipe per day (the phone's date), `PUT/DELETE /api/v1/tonight`.
- Recipe import (`POST /api/v1/recipes/import {url}`) reads the page's schema.org
  JSON-LD into a draft and saves nothing; the phone shows it to be checked and
  saved. Only http(s) on the default port to public addresses: each hop's DNS
  answer is checked (no LAN, loopback, link-local or 100.64/10 Tailscale) and
  pinned, three redirects, 10 s, 3 MB.
- Example recipes are made up (`recipes::EXAMPLES`), added only when someone taps
  "Add example recipes" (`POST /api/v1/recipes/examples`), marked `example`. Never
  invent or import the household's real recipes.
- Every response carries a CSP (`content_security_policy` in `lib.rs`): scripts,
  styles and images from the app only (`img-src 'self'`, SA-41), and fetches to
  the app and `KERN_ORIGIN` only. `index.html`'s one inline style is allowed by its
  hash; `web/test/csp.test.ts` fails if they drift. No inline scripts or style
  attributes (set styles through `element.style`).
- "Move X to the Y list" (`/voice/move`) and "clear the Y list" (`/voice/clear`)
  need a store Kitchen Brain knows; clearing never falls back to the main list.
  A cleared list's open items are saved as the set "Cleared from Y", so they
  can be put back from the app. "Take X off the Y list" removes it from that list only.
- Never test write commands (add, remove, move, clear, have, low, bought)
  through the live Home Assistant or Kitchen Brain: they change the
  household's real lists. Use the integration tests.
- Parakeet writes one line per request to `parakeet-data/heard.jsonl` on
  Avrana (90 days). The puck only streams audio after its wake word, so it is
  also the wake log: `python3 wake-report.py parakeet-data/heard.jsonl` lists
  likely false wakes, to tune Hey Jimmy's cutoff.
- The puck speaks with Kokoro (`af_heart`, Wyoming `tts.kokoro`, G9 `~/kokoro`).
  `ha/tts-warm.sh` (cron on the G9, Mondays after `phrase-report.sh`) renders the
  replies in `src/voice.rs` for the stock and most-used items, the clock and timers
  into Home Assistant's TTS cache in the puck's audio format, so they play at once.
  It only reads household data. If a reply sentence in `src/voice.rs` changes, change
  it in `ha/tts-warm.py` too (else it is just rendered on demand, a little slower).
- `ops/kb-test/` is a separate test copy for Kern (compose project `kb-test`,
  port 8611, its own database, made-up data from `seed.sh`). It never holds
  household data. How to run it: kern repo `docs/phase-0.5/kb-test-env.md`.
- Database backups: `ops/backup-db.sh`, nightly from the G9 user crontab at 03:30 UTC (NetBox has no cron).
  Target `KB_BACKUP_DIR`, default `/srv/kern/backups/kitchen-brain` (LUKS volume; the script falls back to
  `~/kitchen/backups` with a warning until the owner creates it), files 0600 in a 0700 directory, age-encrypted
  when `<dir>/.age-recipients` exists, 30 days kept, optional best-effort copy (`KB_BACKUP_COPY_TO`). The
  encrypted off-site job in the Kern repo (`ops/g9/backup`) also covers this database once the owner enables it.
  Test: `sh ops/test-backup-db.sh`, `sh ops/test-restore-db.sh`. Owner steps: `docs/OWNER-STEPS.md`. Each run reports to Home Assistant through
  a webhook whose URL is in `<dir>/.ha-webhook` (or `~/kitchen/backups/.ha-webhook`; not in git).
- Alerts: `ha/kitchen_alerts.yaml` (HA package) watches:
  - Kitchen Brain's `/healthz`;
  - Parakeet and Piper;
  - the puck;
  - the nightly backup report.

  A problem shows as an HA notification. From 8 am to 9:30 pm the puck also
  says it out loud. Problems still there get repeated at 8:30 am.
- Moving HA to its own box: `docs/smart-home-box-migration.md`, with
  `ops/smarthome/prepare-box.sh` (on the new box) and `ops/smarthome/move-ha.sh`
  (on Avrana: check, prep, go, rollback).
- Avrana and NetBox (user cody) have each other's SSH keys: `ssh avrana`
  from NetBox, `ssh netbox` from Avrana.
- One row per real thing in `items`; lists and the pantry both point at it.
- Schema changes are new numbered files in `migrations/`. Never edit an applied one.
- Use runtime `sqlx::query*` functions, not the compile-time `query!` macros,
  so the build needs no database.
- The app must keep working with no network: every user action changes local
  state first and is queued for the server.
- Money, when receipts arrive, is integer cents.
- Kroger (`docs/kroger.md`): off unless `secrets/kroger.env` (mounted at /run/secrets) holds
  KROGER_CLIENT_ID and KROGER_CLIENT_SECRET; then GET /api/v1/kroger says enabled and the app
  shows it, else every other Kroger route is 404 and the app shows nothing. Never print, log or
  commit the keys. One household store (`kroger_store`: Locations API id + the list that shops
  there, "Fred Meyer" to start). On that list the household's aisle headings stay (hand moves
  win) but go in Kroger's aisle order; lines show "Aisle 12" and the product's price or sale
  price. Each item means one product picked (`kroger_choices`), or "Any brand" of some search
  words, and with nothing picked, by default "Any brand" of its name (owner, 2026-12-16): the top
  result sets the size, the cheapest in stock of that size among the top 10 wins, settled again
  each look and at send time. The list's top line shows Pick next to Send to cart while lines
  still need a product (names under 3 letters, or nothing found). Send to cart (app, or voice "send the
  Fred Meyer list to my cart", POST /api/v1/voice/kroger-cart) only adds to the household's
  Kroger cart (PUT /v1/cart/add): it never checks out, never ticks anything, and skips lines
  already sent with the same product and quantity. Kroger answers are cached in Postgres
  (prices a day, aisles a week) and calls are capped well under the daily limits. The account
  is connected once from a browser on the redirect URI's address (/kroger/connect: form POST,
  one-use state + cookie); the refresh token never leaves the server.
- Products (`docs/products.md`): `products` is keyed by GTIN-14, `product_ids` keeps every
  retailer id raw as received (`gtin14` NULL until known, `no_gtin` says why), `item_products`
  maps an item to many products. Lists and the pantry stay on items. Raw ids become GTINs only
  through the normalizers in `src/products.rs` (one per source, each tested). Never zero-pad a
  Kroger code: its 13 digits drop the check digit, so GTIN-14 = "0" + upc[1..] + check(upc[1..]).
  Costco item numbers stay NULL until a person confirms; store-only codes (PLUs, random weight)
  are never products. Rows come from the startup backfill (idempotent) and one call at the end
  of `kroger.rs` `keep_products`; a Kroger pick of one product links its item (trigger on
  `kroger_choices`). Registering never fails a Kroger call. Read-only: GET
  /api/v1/products/{gtin}[?source=] and GET /api/v1/items/{id}/products. No scanning.
- Enrichment (`docs/products.md`, `src/enrich.rs`): `product_facts` holds what Open Food Facts and
  FoodData Central returned for products an item means, each fact with its source, source id,
  fetched time and license. Only a background loop fetches (a few products at a time, paced,
  never on a request path); the routes read the cache; offline, the facts are just absent.
  Never store a value a source didn't return: missing is unknown, and an empty allergen list is
  unknown. Enrichment is OFF by default (it sends product barcodes to world.openfoodfacts.org, and to
  api.nal.usda.gov with a key): it runs only with `ENRICHMENT=on`; FDC also needs `FDC_API_KEY`. No
  picture is ever fetched (img-src is 'self'). Tests use recorded responses in
  `tests/data/enrich`, never the network. `src/reconcile.rs` picks a display value when sources
  disagree (fixed priors, no model). Household exclusions (`diet_exclusions`, default none) are
  checked by `src/diet.rs` before `src/substitutes.rs` suggests a product.
- Phone writes that are not idempotent carry `X-Request-Id` (`src/idem.rs`, the phone queue stamps one id per queued
  change, kept across retries and app restarts): the first 2xx answer is kept in `applied_requests` (`hdr:` prefix) and
  the same id again gets it back with `X-Replayed: true` and changes nothing; a failed try is forgotten; same id with
  another method/path/body is 409. New queued ops get this for free; routes with a body `requestId` keep using that.
- Send to cart takes turns (`Kroger.send_turn`) and accepts an optional `requestId` that makes a
  retry return the first answer (`applied_requests`, same rules as /inventory).
- Receipts (`docs/receipts.md`): `POST /api/v1/receipts {text | json, retailer?, purchasedAt?}`. A line becomes a
  BOUGHT only on a certain match (a person's remembered answer, a GTIN linked to exactly one item, or the line's
  name exactly an item's name or plural); anything else, or evidence that disagrees, waits in
  `GET /api/v1/receipts/review` and changes nothing until a person confirms or ignores it. The event is written at
  the receipt's own time (source `receipt`); a BOUGHT a person logged within `store::RECEIPT_WINDOW` (24 h either
  side) is the same purchase and is not logged twice. The same receipt (retailer + id, or content) again changes
  nothing. One BOUGHT per item per receipt; quantities and prices (integer cents) are kept, never used for stock.
  The synthetic fixtures are `tests/fixtures/receipts`; `fixtures/` is never read.
- Photo receipts (`docs/receipts-photo-api.md`): `PUT /api/v1/receipts/scans/{uuid}` (a JPEG or PNG, up to 12 MiB, the
  uuid makes a retry the same scan) reads in the background (preprocess, tesseract, `receipts::parse_text`, optionally the
  job runner) into a proposal. **Nothing is applied until a person confirms** (`POST .../confirm` with their answer for each
  line: item / new / ignore); the confirm goes through the same `receipts::ingest_one` with the receipt format `photo`.
  A receipt purchase **ticks** the list line (it is not deleted); `receipt_lines.entry_id` makes `POST /receipts/{id}/undo`
  exact. One global advisory lock (`7331001`) serialises receipt writes and `store::lock_item` serialises per item, so the
  same trip as photo, text and Kroger JSON, and a tick-off before or after, are one purchase in any order. A tick-off
  or a Pantry "Bought" right after a receipt BOUGHT (newest event, inside `RECEIPT_WINDOW`) adds nothing; un-ticking never
  deletes a receipt's BOUGHT. Prices go to `price_observations` (item, retailer, day, cents; `GET /items/{id}/prices`).
  The model, if any, is a suggestion: `jobs::validate` keeps a field only when the OCR text itself shows it.
  **Retention**: photos live only in `RECEIPT_IMAGE_DIR` (files 0600, dir 0700) and are deleted on confirm or discard; an
  unconfirmed scan and its photo expire after 7 days (a failed one after 1); the OCR text and the proposal stay with a
  confirmed receipt.
  Env: `RECEIPT_IMAGE_DIR` (unset = capture off), `TESSERACT_BIN`, `RECEIPT_OCR_PSM` (6), `RECEIPT_OCR_SECS` (120),
  `RECEIPT_PREPROCESS=off|light|full` (light), `RECEIPT_MODEL=off|auto|always` (auto), `RECEIPT_MODEL_WAIT_SECS` (90), `KERN_JOBS_URL`,
  `KERN_JOBS_TOKEN_FILE` (KB's own token, the `kb` client of kern-jobs; never Kern core's file: `docs/jobs-credential.md`). The eval harness is `tests/receipt_eval.rs` with `tools/receipt-eval/`.
- Buying rhythm (`GET /api/v1/replenish`): usual gap in days, confidence, and "due" (the existing rule). Tonight's
  ranking has one more key after missing, check and low: fewer Have lines whose item is overdue by its own
  rhythm (`replenish::shaky`). With no history the order is exactly as before.
- Never touch the other stacks on the host (`kitchen-prod`, `netbox-lab`,
  `ng-rehearsal`, `ng-core`).

## Phone app design
- The assistant is called **Gemmy** everywhere a person reads or hears it (owner, 2026-12-23). "Kern" stays in code, routes,
  headers, env vars, saved keys (`k2:kernToken`) and `X-Who`. `web/test/copy.test.ts` fails on a "Kern" in the app's words.
  Its icon is a filled heading with two lines under it; never a sparkle, a burst or a bubble. It must not look like
  Gemini or Claude.
- "Who added / ticked it" shows people only: Gemmy (voice and the assistant; "Kern" on the wire) is a program, so its
  name is never shown (`other()` in `web/src/state.ts`; owner, 2026-12-16). It's still stored.
- Places (owner, 2026-12-26): no tabs. Home (`board.ts`) says everything and each thing on it opens its place: the store
  names open List, the dinner opens Dinner (`tonight` in code), what's out opens the Pantry, and a row of words has the
  rest. Along the bottom everywhere: Ask Gemmy (opens the chat window, `talk.ts`), a mic that opens it already listening,
  and away from Home a Home button. "Full screen" opens the conversation; its arrow goes back where you were. Other
  stores are words under the store's name in
  List (Fred Meyer, Costco, Target, Natural Grocers to start; each phone can
  hide tabs it doesn't use, and a hidden tab still shows while something is
  on it). The add box sits at the top so the keyboard never covers it. "History and sets"
  at the foot of the List and Pantry opens the Kitchen sheet: rhythm, what runs out,
  how often, saved sets. The sliders button on Home opens Settings: this phone's name,
  theme, text size, where the app opens, keep screen on, what the list shows,
  Pantry grouping; the household's Stores, Aisles and Categories editors; sync,
  a download of everything, and a reload from the server.
- Settings are per phone (`state.settings`, localStorage), except Stores,
  Aisles and Categories, which are the household's (server). The main store
  is `lists.is_default`: voice and Pantry Out taps go there when no store is
  named, so renaming a store never breaks voice. Deleting a store moves its
  unbought lines to the main store; the main store can't be deleted.
- Categories are what kind of thing it is (Fresh, Fridge & freezer, Dry goods,
  Cleaning & laundry…), whatever the store. Each aisle names a category; an
  item can pick its own (`items.category_id`), else it follows its aisle, else
  Other. The Pantry groups A to Z, by aisle or by category (menu on the first
  button of the jump bar, remembered per phone).
- A tap does the row's main thing (tick it; in the Pantry, open its choices). "Edit" in the List's header makes a tap open
  the item instead; a long press opens it any time. No swiping, and no ··· on the rows.
- No bubbles, pills, shadows, gradients, shimmer, emoji or decorative icons, no rounded cards, never a box in a box. The only
  floating message is the notice bar: an undo after a change (6 s), or a short note (4 s); nothing
  asks "are you sure". Ticks have no undo bar: tapping again is the undo.
  Icons are the inline SVGs in `web/src/dom.ts`.
- The look is Signs (owner, 2026-12-26). What needs you is the biggest thing on the page and each kind of thing has its own
  form: something late is a red sign, a timer is a block that empties, dinner and the film are lengths from now that end at
  a time, a light is a well as full as it is bright. Everything else is plain words with the names in it, never a count
  where a name fits. Nothing shows when there's nothing to say, so a quiet Home is mostly empty on purpose. From 3 to 9 PM
  dinner is a sign; otherwise it's a line.
- The day (owner, 2026-12-26): the temperature and the sky in words sit beside the date and open the forecast; what's on the
  calendar and the reminders are lines in the order they come, before the shopping. Something starting within the hour is a
  sign in ink (never red). `day.ts` fetches and keeps it, `daywords.ts` says it, `day-view.ts` is the sheets. A calendar that
  couldn't be read is named, never passed off as a free day.
- One typeface, Archivo (self-hosted variable woff2, Latin, `web/public`, with its OFL licence), in three voices: `.sign`
  (narrow, heavy), `.num` (narrowest, for times and amounts), `.bill` (wide, heavy, for food and films). Square corners, 2px
  ink rules between things. Mono is only for code. Sizes are in rem; "Large text" raises the root size, so everything
  grows. Header words stop at about 1.3x.
- Words on screen: say it the way you would across the kitchen. State first, then what to do, in one or two short sentences.
  No "just now" or "right now" padding, no "so nothing changed" when the state already shows it, no jokes, no reassurance, no
  em dashes or semicolons. "Couldn't save that. Try again."
- Colors live in `web/src/palette.ts`, one table each for light and dark; `web/test/palette.test.ts` checks contrast and that
  `style.css` starts with the same ones. A color is a kind of thing: red is late and nothing else (not delete, not errors),
  teal is food, blue is the TV, yellow (`--lit`) is a light that's on. Buttons with no kind are ink. Never orange.
- Copy is short and plain; no helper sentence where the layout already says it.
- Motion answers something the person did and is over within 300 ms: a press
  tints the row, the tick and strike-through draw in, rows glide to their new
  place (`glide()` in `render.ts`), the sheet rises and can be pulled down.
  One ease-out curve (`--out`), never ease-in. Animate with transitions or the
  Web Animations API, not keyframes on rows, because rows are redrawn. All of
  it stops under Reduce Motion. A checked row stays put for a moment before
  moving so several can be ticked in a row.
- Loading: saved data shows at once. The skeleton appears only on the very
  first load and only after 250 ms; "Saving" appears only if it takes over a
  second. `render()` skips the redraw when nothing on screen would change.
- The Pantry is built for "I don't remember what I filed it under". It is A to Z
  by default, with a letter bar to jump; the first
  button in the bar switches to by-aisle (remembered per phone). The find box
  matches names, plurals, a typo or two, short forms ("pb", "tp") and words for
  places ("fridge", "bathroom"), each result with its aisle (`web/src/find.ts`).
  A miss offers "Keep it in the Pantry" and "We're out of it" (POST
  /api/v1/stock). Tapping Pantry again clears the search.
- Aisles are ones people can guess: no catch-alls (Household was split into
  Cleaning, Laundry, Paper goods and Personal care; Condiments and Breakfast &
  spreads came out of Sauces). A new item's aisle comes from `guess_aisle`:
  lessons from hand moves first, then "frozen"/"canned" up front, then telling word pairs and words
  (`AISLE_PAIRS`, `AISLE_WORDS`, last word first), then whole-word overlap with
  catalog names, else Other. A new thing's notice says where it went
  ("Cat litter went in Pets · Change"); Change opens the aisle picker, which
  can make a new aisle too. The item sheet's Aisle row opens the same picker;
  the Kitchen sheet and the foot of the Pantry open the Aisles editor. An open
  sheet hosts the notice so its Undo stays tappable.
- All drawing goes through `row()` and `section()` in `web/src/render.ts`, except Home and Dinner;
  the small menu and long press live in `web/src/menu.ts`.
- History shows where it is used, in sentences: "N usual things due · Review"
  at the top of a list (one card at a time: Need it, Have it, Not now),
  "Probably due" (at most three) and "Keeps running out" under Pantry rows, and
  the Kitchen sheet. The only picture is a strip of dots for recent purchases
  with a hollow one where the next is expected. Wording lives in
  `web/src/insight.ts`. Anything without enough history is left out.
- Aisles are named the way people say them and ordered as a Fred Meyer walk,
  cold things last. The order is a guess until the store's real order is learned.
- Dinner: the pick, or the best idea, with what it's made of joined under the name (a line for what's here, dots for what
  might be, a gap for what's missing), when you'd eat if you start now (`recipes.minutes`: from the page's own times or typed
  in; null when nobody said, never guessed) and "Cook"; then the others, then what's out or low with "Add it". Cooking
  puts the steps on Home one at a time (`state.cooking`, this phone, today only), with a timer when the step names a
  length (`stepSeconds`). Adding what's missing goes to each one's usual store, through the normal queued add, with Undo. A recipe's own sheet still says how it stands ("Ready", "Check eggs", "Needs
  milk"). Recipes are saved on the phone first and queued like everything else;
  only importing a link needs a connection.
- Typing an item shows "Added x" with Undo (one tap; the new row may be below the fold); a brand-new item's notice
  has Undo and Change. Settings > Gemmy (paired phones): Connections, Avrana, Documents, each person's own cloud and
  assistant-account switches, what it remembers (own + household, never the other person's), forget one / forget
  conversations, unpair. It calls kern-core `/api/v1/me/*`, `/memory` and `/knowledge` with this phone's device token and
  never names a member (`web/src/me-api.ts`; kern-core takes the member from the token). A part the server doesn't have
  isn't shown.
- The Gemmy tab talks to kern-core directly with this phone's device token (it never passes through Kitchen Brain). It
  is a ledger, not a chat: each ask is a tinted band (the words, the time, a tick), and what came of it sits under it in
  rows. No bubbles, names or avatars.
  - The tick means simply done. Never on a question, a request still to be met, a failure or part of one, or an answer
    from a server that can't say.
  - Say it once: rows that all share a state show no state word; one item has no rows.
  - One action per result, named for its effect (Undo, Turn back on, Add carrots); it goes when it has expired.
    A choice is a full-width row and collapses to the one chosen. Yes/no are full-width buttons naming the act.
  - Everything shown as done comes from the server's `results` and `outcome`, never from the model's words. A server
    that sends neither gets plain text: no tick, no actions.
  - A retry never repeats a change: "Try again" only when the server said nothing changed; after a lost connection
    "Check" asks with the same turn id, and the words never claim nothing happened.
  - Header: "Gemmy", "Earlier", "Settings", in words. Sheets and pages here have Close at the top left. A new chat starts
    after 30 quiet minutes and from the top of Earlier. Copy, Try again and Edit are on demand (the band is the button).
  - The box says "Ask or tell Gemmy", with "Send" and then "Stop"; on a phone Return adds a line and the keyboard stays up.
    A strip above it shows only for a question waiting or a failed send.
  - Motion: rows appear once (160 ms), the tick draws (200 ms), no typing effect; none under Reduce Motion.
  - In every place the page holds still and only `#view` scrolls (`#answerbody` in the answer sheet). The thread is one node that
    updates itself: never rebuild it, or scrolling, focus and screen readers break. Model words go through
    `markdown.ts` only. The kill switch turns the tab off and nothing else. Chats are kept on the phone only.
    See `docs/kern-tab.md`.

## Commands (on the host, in this folder)
- Tests: `docker compose -f docker-compose.dev.yml run --rm test`
  (each test gets its own throwaway database)
- Run:   `docker compose -f docker-compose.dev.yml up -d --build`
- Web typecheck and build locally: `cd web && npm run build`; web tests: `cd web && npm test`

## Not built yet
HTTPS and access away from home (and with it Web Push and Siri Shortcuts from
outside the house), sign-in, database backup,
managing lists from the app, a Mealie
bridge, and the Home Assistant to-do entity. See
`docs/research/2026-12-11-next.md`.
