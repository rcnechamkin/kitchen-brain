-- What a person confirmed in the receipt review, remembered so the same thing is not asked
-- twice. A key means one item (or, with item_id NULL, "not a household item": a bag fee).
--   gtin  the product's GTIN-14                      (any retailer)
--   code  '<products source>:<raw code>'              (a Costco item number, a Target id)
--   name  '<retailer>:<the line's name key>'          (what the register printed)
-- Only a person writes here. A wrong row would log wrong purchases, so rows are plain and
-- can be deleted by hand: DELETE FROM receipt_aliases WHERE kind = 'name' AND key = '...';
CREATE TABLE receipt_aliases (
    kind         TEXT NOT NULL CHECK (kind IN ('gtin', 'code', 'name')),
    key          TEXT NOT NULL CHECK (key <> '' AND length(key) <= 200),
    item_id      UUID REFERENCES items(id) ON DELETE CASCADE,
    confirmed_by TEXT NOT NULL DEFAULT '',
    confirmed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (kind, key)
);
CREATE INDEX receipt_aliases_item ON receipt_aliases (item_id);
