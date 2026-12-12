-- Telemetry: one row every time an item's stock really changes.
--   OUT    someone said or tapped that we ran out (it went on a list)
--   BOUGHT it was checked off in the store
--   HAVE   someone corrected the pantry ("we do have it"); not a purchase
-- Buying frequency, how long things last and how long we go without are all
-- derived from this log, so nothing here is ever updated in place.
CREATE TABLE item_events (
    id      BIGSERIAL PRIMARY KEY,
    item_id UUID NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    kind    TEXT NOT NULL CHECK (kind IN ('OUT', 'BOUGHT', 'HAVE')),
    source  TEXT NOT NULL CHECK (source IN ('voice', 'app', 'pantry')),
    list_id UUID REFERENCES lists(id) ON DELETE SET NULL,   -- where it was listed / bought
    at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX item_events_item_at ON item_events (item_id, at);
