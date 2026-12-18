-- Two small household settings that products need.
--
-- 1. Dietary / allergen exclusions (default none). Kroger substitution suggestions never offer
--    a product that contains one (src/diet.rs). `term` is what a person typed, lower case
--    ("peanut", "dairy", "cilantro"); known allergen words are matched against allergen tags
--    and ingredient text, any other word against ingredient text and the product's name.
--    allow_unverified: with exclusions set, a product whose allergens and ingredients are
--    both unknown is only suggested when this is on (default off, the safe side).
-- 2. Prices a person noted by hand (Costco, Target: no official API, nothing is scraped).
--    Integer cents, append-only; the newest per store is the current one.
--
-- Rolling back to an older image: DROP TABLE product_prices, diet_exclusions, diet_settings;
-- DELETE FROM _sqlx_migrations WHERE version = 19;
CREATE TABLE diet_exclusions (
    term     TEXT PRIMARY KEY CHECK (term = lower(term) AND length(term) BETWEEN 2 AND 40),
    added_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE diet_settings (
    id               BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    allow_unverified BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO diet_settings (id) VALUES (TRUE);

CREATE TABLE product_prices (
    id        BIGSERIAL PRIMARY KEY,
    gtin14    TEXT NOT NULL REFERENCES products(gtin14) ON DELETE CASCADE,
    store     TEXT NOT NULL CHECK (length(store) BETWEEN 1 AND 40),
    cents     INTEGER NOT NULL CHECK (cents > 0 AND cents <= 10000000),
    -- The package it was the price of ("48 oz", "2 pack"), as written; may be empty.
    package   TEXT NOT NULL DEFAULT '' CHECK (length(package) <= 40),
    noted_by  TEXT NOT NULL DEFAULT '',
    noted_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX product_prices_gtin ON product_prices (gtin14, store, noted_at DESC);
