-- What moving an item to another aisle teaches the guess for new items: its last word
-- ("litter") and last two words ("cat litter") now mean that aisle. Newest lesson wins.
CREATE TABLE aisle_lessons (
    phrase    TEXT PRIMARY KEY,
    aisle_id  UUID NOT NULL REFERENCES aisles(id) ON DELETE CASCADE,
    taught_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
