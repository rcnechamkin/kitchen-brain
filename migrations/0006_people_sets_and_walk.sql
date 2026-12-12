-- Who did what (each phone names itself; voice leaves it blank), how many of an
-- item we usually get, saved sets of items, who is shopping right now, two more
-- aisles, and the store walk learned from the order things get ticked off.

ALTER TABLE list_entries
    ADD COLUMN added_by   TEXT NOT NULL DEFAULT '',
    ADD COLUMN checked_by TEXT NOT NULL DEFAULT '';
ALTER TABLE item_events ADD COLUMN who TEXT NOT NULL DEFAULT '';
ALTER TABLE items ADD COLUMN usual_quantity INTEGER NOT NULL DEFAULT 1
    CHECK (usual_quantity BETWEEN 1 AND 99);

-- "Taco night", "Costco run": items added to a list together.
CREATE TABLE sets (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name       TEXT NOT NULL,
    name_key   TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE set_items (
    set_id  UUID NOT NULL REFERENCES sets(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    PRIMARY KEY (set_id, item_id)
);

-- Someone is in a store: set by ticking something off, ended by clearing the cart
-- or after an hour without a tick.
CREATE TABLE shopping (
    who     TEXT PRIMARY KEY,
    list_id UUID NOT NULL REFERENCES lists(id) ON DELETE CASCADE,
    since   TIMESTAMPTZ NOT NULL DEFAULT now(),
    until   TIMESTAMPTZ NOT NULL
);

UPDATE aisles SET position = position + 2 WHERE position > 16;
INSERT INTO aisles (name, position) VALUES ('Pets', 17), ('Pharmacy', 18);

-- Where each aisle comes in the walk round each store, 0 (first) to 1000 (last).
-- Starts from the hand-set order and moves towards the order aisles are first
-- ticked off in on each trip (trips that touched at least three aisles). The
-- hand-set order counts as two trips, so one odd trip cannot reshuffle the list.
CREATE VIEW aisle_walk AS
WITH trips AS (
    SELECT e.list_id, (e.at AT TIME ZONE 'America/Los_Angeles')::date AS day, i.aisle_id, min(e.at) AS first_at
    FROM item_events e JOIN items i ON i.id = e.item_id
    WHERE e.kind = 'BOUGHT' AND e.list_id IS NOT NULL
    GROUP BY 1, 2, 3
), ranked AS (
    SELECT list_id, aisle_id,
           (rank() OVER (PARTITION BY list_id, day ORDER BY first_at) - 1)::float8 AS k,
           count(*) OVER (PARTITION BY list_id, day) AS n
    FROM trips
), learned AS (
    SELECT list_id, aisle_id, percentile_cont(0.5) WITHIN GROUP (ORDER BY k / (n - 1)) AS r, count(*) AS trips
    FROM ranked WHERE n >= 3 GROUP BY 1, 2
), prior AS (
    SELECT id AS aisle_id, position::float8 / GREATEST((SELECT max(position) FROM aisles), 1) AS r FROM aisles
)
SELECT l.id AS list_id, p.aisle_id,
       round(1000 * (2 * p.r + COALESCE(x.r * x.trips, 0)) / (2 + COALESCE(x.trips, 0)))::int AS pos
FROM lists l CROSS JOIN prior p LEFT JOIN learned x ON x.list_id = l.id AND x.aisle_id = p.aisle_id;
