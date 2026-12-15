-- An item can usually be bought at more than one store. The set is the stores it
-- shows on; empty = any store. usual_list_id stays as the first of the set (where
-- "I'm out of X" files it), so voice, recipes and older clients keep working.
-- Store ids in the set are kept tidy by `store::delete_list` (arrays can't hold a foreign key).
ALTER TABLE items ADD COLUMN usual_list_ids UUID[] NOT NULL DEFAULT '{}';
UPDATE items SET usual_list_ids = ARRAY[usual_list_id] WHERE usual_list_id IS NOT NULL;
