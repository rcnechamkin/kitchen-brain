-- Recipes and tonight's pick. Kitchen Brain owns recipes (Kern 0.5-10, K-1; Mealie is not run).
-- Ingredient lines are kept as written. Which catalog item a line means is worked out when
-- it is read (`recipes::match_line`), so new and renamed items are picked up without a rewrite.
-- Nothing here holds amounts of stock: a line's "2 cups" is only text to cook from.
CREATE TABLE recipes (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name        TEXT NOT NULL,
    name_key    TEXT NOT NULL UNIQUE,           -- lowercase, single spaces
    ingredients TEXT[] NOT NULL DEFAULT '{}',   -- one line each, as written
    steps       TEXT[] NOT NULL DEFAULT '{}',
    serves      TEXT NOT NULL DEFAULT '',
    source_url  TEXT NOT NULL DEFAULT '',       -- where it was imported from, if anywhere
    example     BOOLEAN NOT NULL DEFAULT false, -- one of the built-in made-up examples
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- What we're having, one pick per day (the phone's own date). History of picks
-- is what "made it recently" means in the ranking.
CREATE TABLE tonight (
    day       DATE PRIMARY KEY,
    recipe_id UUID NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    who       TEXT NOT NULL DEFAULT '',
    at        TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX tonight_recipe ON tonight (recipe_id, day DESC);
