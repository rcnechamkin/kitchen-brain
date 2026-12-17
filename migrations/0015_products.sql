-- Product identity (roadmap phase 1). A product is one real thing on a shelf, keyed by its
-- GTIN-14. Every retailer identifier is kept raw, exactly as received, in product_ids, and
-- points at a product once its GTIN is known. Items (the household's words, "Oat Milk")
-- map to many products. Lists and the pantry keep working on items; nothing here changes
-- them. The normalizers that turn raw identifiers into GTIN-14s are in src/products.rs
-- (one per source); the rows are filled from what Kroger already told us (backfill at
-- startup, then every product Kroger returns).
--
-- Rolling back to an older image: nothing older reads these tables, but sqlx won't start an
-- image that doesn't know an applied migration, so first:
-- DROP TRIGGER kroger_choice_links ON kroger_choices; DROP FUNCTION kroger_choice_link();
-- DROP TABLE item_products, product_ids, products; DELETE FROM _sqlx_migrations WHERE version = 15;

CREATE TABLE products (
    gtin14      TEXT PRIMARY KEY CHECK (gtin14 ~ '^[0-9]{14}$'),
    brand       TEXT NOT NULL DEFAULT '',
    name        TEXT NOT NULL DEFAULT '',
    size        TEXT NOT NULL DEFAULT '',
    -- Where brand, name and size came from ('kroger' for now; 'off' and others later).
    provenance  TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Every identifier a retailer or database gave us, as it gave it. gtin14 is NULL until it
-- is known: Costco item numbers until a person confirms a match, Target ids until Target
-- says their UPC, store-only codes (produce PLUs, random-weight and in-store codes) for good.
-- no_gtin says why.
CREATE TABLE product_ids (
    source        TEXT NOT NULL CHECK (source IN (
                      'kroger_upc13', 'kroger_product_id', 'costco_item', 'target_tcin',
                      'target_dpci', 'receipt_code', 'off')),
    raw_id        TEXT NOT NULL CHECK (raw_id <> '' AND length(raw_id) <= 64),
    gtin14        TEXT REFERENCES products(gtin14) ON DELETE SET NULL,
    no_gtin       TEXT CHECK (no_gtin IN ('restricted', 'invalid', 'unconfirmed', 'store_id')),
    first_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    seen_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (source, raw_id),
    CHECK (gtin14 IS NULL OR no_gtin IS NULL)
);
CREATE INDEX product_ids_gtin14 ON product_ids (gtin14);

-- Which products an item means. how: 'kroger_pick' (the household picked it at Kroger;
-- kept after the pick changes, since it is still that kind of thing).
CREATE TABLE item_products (
    item_id   UUID NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    gtin14    TEXT NOT NULL REFERENCES products(gtin14) ON DELETE CASCADE,
    how       TEXT NOT NULL CHECK (how IN ('kroger_pick')),
    linked_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (item_id, gtin14)
);
CREATE INDEX item_products_gtin14 ON item_products (gtin14);

-- A Kroger pick of one product links the item to that product, as the pick is saved.
-- (The product is already registered: a pick must come from a search, and every searched
-- product is registered. Picks saved before this ran are linked by the startup backfill.)
CREATE FUNCTION kroger_choice_link() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO item_products (item_id, gtin14, how, linked_at)
    SELECT NEW.item_id, p.gtin14, 'kroger_pick', NEW.chosen_at
      FROM product_ids p
     WHERE p.source = 'kroger_product_id' AND p.raw_id = NEW.product_id AND p.gtin14 IS NOT NULL
    ON CONFLICT (item_id, gtin14) DO NOTHING;
    RETURN NULL;
END $$;

CREATE TRIGGER kroger_choice_links
    AFTER INSERT OR UPDATE OF product_id ON kroger_choices
    FOR EACH ROW WHEN (NEW.product_id IS NOT NULL)
    EXECUTE FUNCTION kroger_choice_link();
