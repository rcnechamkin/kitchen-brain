-- Receipts (WS5). A receipt is a purchase record the household hands us (pasted text, or a
-- Kroger purchase-history export). Each line is matched to a catalog item only when that is
-- certain (a GTIN a person linked before, an exact name or plural, or something a person
-- confirmed earlier); a certain match becomes one BOUGHT event at the receipt's own time. Any
-- other line waits in a review queue and changes nothing until a person confirms or ignores it.
--
-- Nothing here is ever rewritten by the inventory rules, and nothing older reads these tables.
-- Rolling back to an older image first needs:
--   DELETE FROM item_events WHERE source = 'receipt';
--   DROP TABLE receipt_lines, receipts;
--   ALTER TABLE item_events DROP CONSTRAINT item_events_source_check;
--   ALTER TABLE item_events ADD CONSTRAINT item_events_source_check
--       CHECK (source IN ('voice', 'app', 'pantry', 'assistant'));
--   DELETE FROM _sqlx_migrations WHERE version = 20;   (and 21: DROP TABLE receipt_aliases)

ALTER TABLE item_events DROP CONSTRAINT item_events_source_check;
ALTER TABLE item_events ADD CONSTRAINT item_events_source_check
    CHECK (source IN ('voice', 'app', 'pantry', 'assistant', 'receipt'));

CREATE TABLE receipts (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    -- fred_meyer, costco, target, or another snake_case name
    retailer     TEXT NOT NULL CHECK (retailer ~ '^[a-z0-9_]{1,40}$'),
    -- The retailer's own receipt id when the receipt carried one, else 'h:' + the content hash.
    receipt_key  TEXT NOT NULL CHECK (receipt_key <> '' AND length(receipt_key) <= 80),
    -- sha256 of retailer, day and the lines (name, price, quantity, code): the same receipt
    -- pasted twice, with or without its id, is one receipt.
    content_hash TEXT NOT NULL,
    format       TEXT NOT NULL CHECK (format IN ('text', 'kroger_json')),
    purchased_at TIMESTAMPTZ NOT NULL,
    total_cents  INTEGER,
    ingested_by  TEXT NOT NULL DEFAULT '',
    ingested_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (retailer, receipt_key)
);
CREATE INDEX receipts_purchased_at ON receipts (purchased_at DESC);
CREATE INDEX receipts_content ON receipts (retailer, content_hash);

CREATE TABLE receipt_lines (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    receipt_id  UUID NOT NULL REFERENCES receipts(id) ON DELETE CASCADE,
    line_no     INTEGER NOT NULL,
    raw         TEXT NOT NULL,                -- as printed / as the export said
    name        TEXT NOT NULL,                -- raw with code, size and quantity taken out
    key         TEXT NOT NULL,                -- name as a lookup key (lowercase words)
    quantity    INTEGER NOT NULL DEFAULT 1 CHECK (quantity BETWEEN 1 AND 999),
    size        TEXT NOT NULL DEFAULT '',
    price_cents INTEGER,                      -- what was paid for the line, integer cents
    raw_code    TEXT,                         -- the code exactly as received
    code_source TEXT,                         -- products::Source of that code
    gtin14      TEXT,                         -- only when the code is a real GTIN
    item_id     UUID REFERENCES items(id) ON DELETE SET NULL,
    match_how   TEXT CHECK (match_how IN ('gtin', 'name', 'alias', 'person')),
    -- bought:  a BOUGHT event was written for it
    -- covered: that purchase was already logged (a tick-off within the window, or another line
    --          of the same receipt); nothing was written
    -- pending: waiting for a person (nothing changed)
    -- ignored: not a household item, or a person said so
    status      TEXT NOT NULL CHECK (status IN ('bought', 'covered', 'pending', 'ignored')),
    candidates  UUID[] NOT NULL DEFAULT '{}', -- suggestions for the review screen only
    event_id    BIGINT REFERENCES item_events(id) ON DELETE SET NULL,
    resolved_at TIMESTAMPTZ,
    resolved_by TEXT NOT NULL DEFAULT '',
    UNIQUE (receipt_id, line_no),
    CHECK (status <> 'pending' OR (item_id IS NULL AND event_id IS NULL))
);
CREATE INDEX receipt_lines_pending ON receipt_lines (receipt_id) WHERE status = 'pending';
CREATE INDEX receipt_lines_item ON receipt_lines (item_id);
