-- Product enrichment (roadmap phase 2): what public databases say about a product the
-- household has. One row per (product, source): `off` = Open Food Facts (ODbL), `fdc` = USDA
-- FoodData Central Branded Foods (public domain, needs a key, off without one).
--
-- Nothing here is made up. `facts` holds only fields the source returned, under the names in
-- src/enrich.rs `Facts`; a field the source did not return is absent, and the app reads
-- absent as "unknown". Every row carries where it came from (source, source_id), when
-- (fetched_at) and under which license, so each fact the API shows has its provenance.
-- status 'not_found' is a negative cache (the source has no such barcode); 'error' keeps the
-- retry time of a failed fetch (and never replaces a row that has facts). The fetcher
-- (src/enrich.rs) only runs in the background, only for products linked to an item, and
-- Kitchen Brain works the same with this table empty.
--
-- Rolling back to an older image: nothing older reads it, but sqlx wants the migration list
-- to match, so: DROP TABLE product_facts; DELETE FROM _sqlx_migrations WHERE version = 18;
CREATE TABLE product_facts (
    gtin14     TEXT NOT NULL REFERENCES products(gtin14) ON DELETE CASCADE,
    source     TEXT NOT NULL CHECK (source IN ('off', 'fdc')),
    status     TEXT NOT NULL CHECK (status IN ('found', 'not_found', 'error')),
    source_id  TEXT,
    license    TEXT NOT NULL,
    fetched_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- When it is due again (a found row after its TTL, a miss after its, an error at its retry).
    expires_at TIMESTAMPTZ NOT NULL,
    attempts   INTEGER NOT NULL DEFAULT 0,
    facts      JSONB NOT NULL DEFAULT '{}',
    PRIMARY KEY (gtin14, source)
);
CREATE INDEX product_facts_due ON product_facts (expires_at);
