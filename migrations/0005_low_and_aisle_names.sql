-- "Low": still some in the house, worth grabbing if you're at the store anyway.
-- It never puts an item on a list; the list shows low items as optional.
ALTER TABLE items DROP CONSTRAINT items_stock_state_check;
ALTER TABLE items ADD CONSTRAINT items_stock_state_check CHECK (stock_state IN ('UNKNOWN', 'STOCKED', 'LOW', 'OUT'));
ALTER TABLE item_events DROP CONSTRAINT item_events_kind_check;
ALTER TABLE item_events ADD CONSTRAINT item_events_kind_check CHECK (kind IN ('OUT', 'BOUGHT', 'HAVE', 'LOW'));

-- Aisle names as people say them, in a Fred Meyer walk: fresh first, cold last.
UPDATE aisles SET position = position + 100;
UPDATE aisles a SET name = v.name, position = v.position
FROM (VALUES
  ('Produce', 'Produce', 0),
  ('Baked Goods', 'Bakery', 1),
  ('Meat Products', 'Deli', 2),
  ('Meat', 'Meat', 3),
  ('Seafood', 'Seafood', 4),
  ('Grains', 'Pasta & rice', 5),
  ('Canned Goods', 'Cans & jars', 6),
  ('Condiments', 'Sauces', 7),
  ('Oils', 'Oil & vinegar', 8),
  ('Spices', 'Spices', 9),
  ('Baking', 'Baking', 10),
  ('Health Foods', 'Natural foods', 11),
  ('Snacks', 'Snacks', 12),
  ('Sweets', 'Sweets', 13),
  ('Beverages', 'Drinks', 14),
  ('Alcohol', 'Beer & wine', 15),
  ('Household', 'Household', 16),
  ('Dairy Products', 'Dairy', 17),
  ('Frozen Foods', 'Frozen', 18),
  ('Other', 'Other', 19)
) AS v(old, name, position)
WHERE a.name = v.old;
