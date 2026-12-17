-- "Any brand": instead of one product, an item can mean "whatever is cheapest today among
-- what searching these words turns up at the store". Such a pick keeps the search words in
-- any_term and no product_id; a normal pick is the other way round.
-- Rolling back to an older image: first DELETE FROM kroger_choices WHERE any_term IS NOT NULL
-- (the older code reads product_id as always set).
ALTER TABLE kroger_choices ALTER COLUMN product_id DROP NOT NULL;
ALTER TABLE kroger_choices ADD COLUMN any_term TEXT;
ALTER TABLE kroger_choices ADD CONSTRAINT kroger_choices_product_or_any
    CHECK ((product_id IS NULL) <> (any_term IS NULL));
