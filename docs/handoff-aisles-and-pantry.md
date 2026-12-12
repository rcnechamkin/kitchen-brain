# Hand-off: aisles, categories and the Pantry

Paste the prompt below into a new session to pick this work up again.

---

You're picking up Kitchen Brain's aisles, categories and Pantry work. Kitchen Brain is
a local-first grocery and pantry PWA for two people on iPhone.

- Repo: `C:\Users\cnech\Projects\kitchen\kitchen-brain`, branch `main`, remote
  `rcnechamkin/kitchen-brain` (private).
- Stack: Rust server (axum 0.8, sqlx 0.8, Postgres 17) and a vanilla TypeScript PWA
  (esbuild).

Read `AGENTS.md` first. It has the house rules, including the Till Roll design rules.

## Where it stands (as of 2026-12-12, commit 21da2aa)

### Guessing a new item's aisle

`guess_aisle` lives in `src/store.rs` and checks, in this order:

1. Lessons learned from hand moves (`aisle_lessons`, migration 0008). These are the
   name's last two words and last word; the newest lesson wins.
2. A leading "frozen" or "canned".
3. `AISLE_PAIRS`, then `AISLE_WORDS`, checking the last word first.
4. Whole-word overlap with catalog names. The last word counts double, and "Other"
   is excluded.
5. Otherwise, Other.

Moving an item by hand (`update_item` with an `aisle_id`) calls `teach()`.

### Aisles people can edit

Routes:

- `POST /api/v1/aisles` takes `{name, position?, items?}`. The position and items are
  only used to undo a delete.
- `PATCH /api/v1/aisles/{id}` takes `{name?, shift: -1|1}`.
- `DELETE /api/v1/aisles/{id}` moves the aisle's items to Other and returns
  `{name, position, moved}`.

Other can't be renamed or deleted, and names are unique ignoring case.

In the client:

- Ops: `aisleNew`, `aisleEdit`, `aisleDel` in `web/src/types.ts`. They're handled in
  `web/src/sync.ts`, which remaps temp ids.
- Actions: `newAisle`, `renameAisle`, `shiftAisle`, `deleteAisle`, `current()` in
  `web/src/actions.ts`. `current()` re-finds an aisle after a sync replaces the old
  copies. Without it, edits went to stale objects.
- UI: `openAislePicker`, `openAisles`, `openAisle` in `web/src/sheet.ts`. You reach
  them from:
  - the item sheet's Aisle row
  - the Kitchen sheet
  - "Edit aisles" at the bottom of the Pantry
  - the "X went in Y · Change" notice, which fires from `onGuessed` in `sync.ts` for
    new items

### The notice bar

`notify(text, undo?, then?, label?)`. While a sheet is open the notice moves inside
it (`placeNotice` in `render.ts`), so Undo can still be tapped.

### Pantry

- The default sort is A–Z with a letter bar. Each row shows its aisle; a toggle
  switches to sorting by aisle.
- The find box (`web/src/find.ts`) handles aliases, typos and place words.
- When a search finds nothing, it offers "Keep it in the Pantry" (`POST /api/v1/stock`).

### Aisle reshuffle

Migration 0007 split Household and Sauces into aisles people can guess.

## How to build, test and deploy

There's no local Rust or Docker. Everything runs on NetBox, the dev mini-PC (ssh alias
`ng-rehearsal`, app on :8600). Use
`ssh -F /c/Users/cnech/dev/avrana-nextgen-sandbox/rehearsal-ssh/ssh_config -o BatchMode=yes ng-rehearsal`.

**Server tests.** Pipe `tar czf - src tests migrations Cargo.toml Cargo.lock` over ssh,
then run:

```
cd ~/kitchen/kitchen-brain && rm -rf src tests migrations && tar xzf - && docker compose -f docker-compose.dev.yml run --rm test
```

Last run: 6 unit and 25 integration tests passed.

**Web build.** Run `cd web && npm run build`.

**Deploy.** Tar the server files plus `web/src web/public web/sw`, run `rm -rf` on the
same folders on NetBox, then run
`docker compose -f docker-compose.dev.yml up -d --build api`.

**Database.** Pipe SQL over ssh into
`docker compose -f docker-compose.dev.yml exec -T db sh -c "psql -U \$POSTGRES_USER -d \$POSTGRES_DB -At"`.
Never print the database password.

**Browser checks.** Use Playwright with Edge (`chromium.launch({channel:'msedge'})`)
against a forwarded port 8600.

- Scripts that ran before (`shots3.js`, `find.js`, `az.js`, `aisles.js`) lived in a
  session scratchpad and may be gone. Rebuild them as needed.
- Use random names for test items (e.g. `zq…`).
- Afterwards, remove test items and `aisle_lessons` rows from the live database.
  Test lessons leak into real guesses.

## Open ideas, not built

- **Single-word lessons are broad.** Moving "granola bars" teaches "bar" to every new
  "… bars". Ideas:
  - only teach the last word after two agreeing moves
  - show a lesson count
- **No way to see or forget lessons in the app.** A "Learned" list in the Aisles
  editor would cover this.
- **Reorder is one step at a time.** Drag to reorder would be faster for big moves.
- **The aisle picker opens scrolled.** It scrolls to the current aisle, so the sheet
  title can scroll out of view.
- **Lists can't be managed from the app yet.**

## Constraints

- Never touch the other stacks on NetBox: `kitchen-prod`, `netbox-lab`,
  `ng-rehearsal`, `ng-core`, `web-preview`.
- Ask before:
  - any change on Avrana (the Home Assistant Low/Bought voice intents are still not
    deployed)
  - wiping the sample data
  - setting up database backups
- `fixtures/` holds household data and never leaves the machine.
- Commits end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
