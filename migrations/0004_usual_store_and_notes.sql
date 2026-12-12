-- Where an item is normally bought ("I'm out of X" goes there unless a list is named),
-- and a free-text note on a list line ("the big one", "2 gallons").
ALTER TABLE items ADD COLUMN usual_list_id UUID REFERENCES lists(id) ON DELETE SET NULL;
ALTER TABLE list_entries ADD COLUMN note TEXT NOT NULL DEFAULT '';
