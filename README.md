# Kitchen Brain

Household grocery and non-perishables inventory.

Say or tap "I'm out of X". X goes on the shopping list and shows as Out in the
Pantry. Checking it off in the store marks it stocked. No barcode scanning, no
quantities, no consumption logging.

- **Server:** Rust (axum, sqlx, Postgres)
- **Phone app:** TypeScript, offline-first PWA (`web/`)
- **Voice:** Home Assistant sentence files in `ha/`

## Run

```
docker compose -f docker-compose.dev.yml up -d --build
```

The app is served on port 8600. Offline use and Add to Home Screen on iOS
need HTTPS in front of it.

## Test

```
docker compose -f docker-compose.dev.yml run --rm test
cd web && npm ci && npm run build
```

Each server test runs against its own throwaway database.

See `AGENTS.md` for layout and rules.
