-- Price history (WS3). What a receipt line cost, per item, store and day: integer cents, the line total
-- as printed, with the quantity as read. Written only for lines that became (or were covered as) a purchase
-- of a known item; never invented. The same price seen twice for the same trip (the photo and the Kroger
-- export of it) is one row.
--
-- Rolling back: DROP TABLE price_observations; DELETE FROM _sqlx_migrations WHERE version = 34;
CREATE TABLE price_observations (
    id          BIGSERIAL PRIMARY KEY,
    item_id     UUID NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    gtin14      TEXT,
    retailer    TEXT NOT NULL,
    day         DATE NOT NULL,
    cents       INTEGER NOT NULL CHECK (cents > 0 AND cents <= 10000000),
    quantity    INTEGER NOT NULL DEFAULT 1 CHECK (quantity BETWEEN 1 AND 999),
    size        TEXT NOT NULL DEFAULT '',
    receipt_id  UUID REFERENCES receipts(id) ON DELETE CASCADE,
    noted_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (item_id, retailer, day, cents)
);
CREATE INDEX price_observations_item ON price_observations (item_id, day DESC);

-- The household-local day a receipt was bought (KB_TZ), so prices and "same trip" checks use the day on the paper.
ALTER TABLE receipts ADD COLUMN day DATE;
