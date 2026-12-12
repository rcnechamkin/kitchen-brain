-- Kitchen Brain owns the whole model: aisles, items, lists and coarse stock.
-- One row per real-world thing; a list entry and a pantry staple are the same item.

CREATE TABLE aisles (
    id       UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name     TEXT NOT NULL UNIQUE,
    position INTEGER NOT NULL                       -- store-walk order
);

CREATE TABLE items (
    id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name             TEXT NOT NULL,                 -- as shown: 'Dishwasher Pods'
    name_key         TEXT NOT NULL UNIQUE,          -- lowercase, single spaces
    aisle_id         UUID NOT NULL REFERENCES aisles(id),
    is_staple        BOOLEAN NOT NULL DEFAULT FALSE, -- shown in the Pantry
    stock_state      TEXT NOT NULL DEFAULT 'UNKNOWN'
        CHECK (stock_state IN ('UNKNOWN', 'STOCKED', 'OUT')),
    state_changed_at TIMESTAMPTZ,
    last_bought_at   TIMESTAMPTZ,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE lists (
    id       UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name     TEXT NOT NULL UNIQUE,
    position INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE list_entries (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    list_id    UUID NOT NULL REFERENCES lists(id) ON DELETE CASCADE,
    item_id    UUID NOT NULL REFERENCES items(id),
    quantity   INTEGER NOT NULL DEFAULT 1 CHECK (quantity > 0),
    checked    BOOLEAN NOT NULL DEFAULT FALSE,
    checked_at TIMESTAMPTZ,
    added_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (list_id, item_id)
);
