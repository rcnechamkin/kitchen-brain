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
- `migrations/`    schema and starting catalog, embedded and run at startup
- `tests/api.rs`   end-to-end tests through the router
- `web/src`, `web/sw`, `web/public`  phone app, service worker, static files
- `ha/`            Home Assistant voice files (they call POST /api/v1/voice/{add,have,low,remove,list}
                   and speak the `speech` field of the reply) and the phrase-sync script
- `fixtures/`      private household data for future receipt work; never leaves this machine

## Rules
- The three inventory rules live in `store.rs` and nowhere else:
  listing an item marks it OUT, checking it off marks it STOCKED, "have it"
  removes it from the lists.
- Stock is coarse on purpose: UNKNOWN, STOCKED, LOW, OUT. Never show quantities
  nobody measured. LOW means some is left: it takes the item off the lists and
  the list shows it under "If you're there" (on its usual store's list, or on
  every list if it has none). Pantry taps go Have, Low, Out, Have.
- Going back from OUT within 10 minutes (to Have or Low) is a correction: the
  OUT row is deleted, as with any other undo.
- Every real stock change writes one row to `item_events` (OUT, BOUGHT, HAVE, LOW).
  Run-out maths (how long it lasts, days without) only looks at OUT and BOUGHT.
  It is append-only history; all frequency and run-out numbers are computed
  from it. Repeated taps and replayed offline changes must not add rows, and
  un-checking an item removes its BOUGHT row (an undo, not a new run-out).
- Removing an unbought line within 10 minutes of listing it is an undo: the OUT
  row is deleted and the state goes back. Later than that, the run-out stands.
- Checking an item off within 10 minutes of listing it is a purchase that was
  never a run-out (typed in at the store): the OUT row is dropped and only
  BOUGHT stays. "Bought it" in the Pantry (POST /stock/{id} with BOUGHT) logs a
  purchase with no list involved; a repeat within 10 minutes is the same one.
- Spoken replies are worded so the item name never needs "is" or "are".
- The server writes every sentence the voice assistant says. Home Assistant
  never invents a confirmation.
- The speech recognizer (speech-to-phrase) only knows catalog items. Its phrase
  file is generated at GET /api/v1/voice/sentences.yaml; a cron job on the Home
  Assistant host fetches it every 15 minutes and retrains when it changes.
  New voice sentences must be added in both `src/voice.rs` and
  `ha/custom_sentences/en/kitchen.yaml`.
- One row per real thing in `items`; lists and the pantry both point at it.
- Schema changes are new numbered files in `migrations/`. Never edit an applied one.
- Use runtime `sqlx::query*` functions, not the compile-time `query!` macros,
  so the build needs no database.
- The app must keep working with no network: every user action changes local
  state first and is queued for the server.
- Money, when receipts arrive, is integer cents.
- Never touch the other stacks on the host (`kitchen-prod`, `netbox-lab`,
  `ng-rehearsal`, `ng-core`).

## Phone app design
- Three places in the bottom bar: List, Pantry, Trends. Stores are text tabs
  inside List. The add box sits at the top so the keyboard never covers it.
- A tap does the row's main thing (tick it, change its stock). Swiping left
  shows Edit and the row's second action; a long swipe runs the last one
  (Remove, with undo). A long press opens the details. No "···" buttons.
- Rows on hairlines, never cards or boxes in boxes. No pills, shadows,
  gradients, shimmer, emoji or decorative icons. The only floating message is
  the undo bar after a removal; nothing asks "are you sure". Icons are the inline
  SVGs in `web/src/dom.ts`.
- The look is a till roll: the list is the receipt before you shop. Names in
  the system sans (SF Pro on iPhone); headings, counts, quantities, notes and
  status words in the system mono (SF Mono). Headings are uppercase with a
  dashed rule and a count. The add box is dashed. No web fonts.
- One accent, ballpoint blue: the checked box and the strike-through, the
  chosen tab's rule, text buttons. Low is amber, Out is red with a dash. Have
  shows no word. Status is otherwise always a word.
- Corners: 2px for things you tap, 4px for the add box, 12px for the sheet.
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
- All drawing goes through `row()` and `section()` in `web/src/render.ts`;
  swipe and long press live in `web/src/swipe.ts`.
- Trends is sentences, not charts: due soon (from the median of the last five
  gaps between purchases), what keeps running out, and how often things get
  bought. Anything without enough history is left out rather than guessed.
- Aisles are named the way people say them and ordered as a Fred Meyer walk,
  cold things last. The order is a guess until the store's real order is learned.

## Commands (on the host, in this folder)
- Tests: `docker compose -f docker-compose.dev.yml run --rm test`
  (each test gets its own throwaway database)
- Run:   `docker compose -f docker-compose.dev.yml up -d --build`
- Web typecheck and build locally: `cd web && npm run build`

## Not built yet
HTTPS and access away from home, sign-in, database backup, receipts and price
history, learning the store's aisle order from check-off order, managing
aisles and lists from the app, a spoken "we bought X" that logs a purchase
(today it is treated as "we have X"), who did what ("Sam added eggs") until
there is sign-in.
