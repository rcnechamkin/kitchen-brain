-- Kroger (Fred Meyer is a Kroger banner): the household's store, which product each
-- item means there, the household's Kroger account for "send to cart", and caches of
-- what Kroger said (products with aisle, price and stock; searches) so the daily
-- rate limits are never near. All of it is unused while the Kroger keys are not set.

-- One row: the Kroger store (a Locations API locationId) and the Kitchen Brain list
-- that shops there. The list starts as "Fred Meyer" when there is one.
CREATE TABLE kroger_store (
    id          BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    location_id TEXT,
    name        TEXT NOT NULL DEFAULT '',
    address     TEXT NOT NULL DEFAULT '',
    list_id     UUID REFERENCES lists(id) ON DELETE SET NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO kroger_store (id, list_id)
VALUES (TRUE, (SELECT id FROM lists WHERE lower(name) = 'fred meyer' ORDER BY position LIMIT 1));

-- One row once the household has connected its Kroger account (cart.basic:write).
-- The refresh token is never sent to any client, and it is useless without the
-- app's client secret, which lives only in secrets/kroger.env (not in this database
-- or its backups). Kroger rotates it on every refresh.
CREATE TABLE kroger_account (
    id            BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    refresh_token TEXT NOT NULL,
    connected_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    refreshed_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- OAuth state for the connect step: one use, ten minutes (checked against a cookie too).
CREATE TABLE kroger_oauth_states (
    state      TEXT PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Products as Kroger described them at one store (aisle, price, promo, stock), compacted.
CREATE TABLE kroger_products (
    location_id TEXT NOT NULL,
    product_id  TEXT NOT NULL,
    data        JSONB NOT NULL,
    fetched_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (location_id, product_id)
);

-- What a search term turned up at one store, best first (empty = nothing).
CREATE TABLE kroger_searches (
    location_id TEXT NOT NULL,
    term        TEXT NOT NULL,
    product_ids TEXT[] NOT NULL,
    fetched_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (location_id, term)
);

-- The product the household picked for an item ("Oat Milk" -> one Kroger product).
CREATE TABLE kroger_choices (
    item_id    UUID PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
    product_id TEXT NOT NULL,
    chosen_by  TEXT NOT NULL DEFAULT '',
    chosen_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Lines already sent to the Kroger cart, so sending twice doesn't double them.
CREATE TABLE kroger_cart_sends (
    entry_id UUID PRIMARY KEY REFERENCES list_entries(id) ON DELETE CASCADE,
    upc      TEXT NOT NULL,
    quantity INTEGER NOT NULL,
    sent_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
