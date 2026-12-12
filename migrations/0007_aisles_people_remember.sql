-- Aisles you can guess without remembering: catch-alls split up, odd ones out moved.
-- "Household" held shampoo and bleach; "Sauces" held vinegar, honey and peanut butter.
-- Each move only applies while the item is still where the catalog put it, so an
-- aisle someone chose by hand is kept.

UPDATE aisles SET position = position + 100;
UPDATE aisles SET name = 'Pasta, rice & beans' WHERE name = 'Pasta & rice';
INSERT INTO aisles (name, position) VALUES
  ('Condiments', 0), ('Breakfast & spreads', 0), ('Cleaning', 0), ('Laundry', 0),
  ('Paper goods', 0), ('Personal care', 0)
ON CONFLICT (name) DO NOTHING;

UPDATE aisles a SET position = v.position
FROM (VALUES
  ('Produce', 0), ('Bakery', 1), ('Deli', 2), ('Meat', 3), ('Seafood', 4),
  ('Pasta, rice & beans', 5), ('Cans & jars', 6), ('Sauces', 7), ('Condiments', 8),
  ('Oil & vinegar', 9), ('Spices', 10), ('Baking', 11), ('Breakfast & spreads', 12),
  ('Natural foods', 13), ('Snacks', 14), ('Sweets', 15), ('Drinks', 16), ('Beer & wine', 17),
  ('Cleaning', 18), ('Laundry', 19), ('Paper goods', 20), ('Personal care', 21),
  ('Household', 22), ('Pets', 23), ('Pharmacy', 24), ('Dairy', 25), ('Frozen', 26), ('Other', 27)
) AS v(name, position)
WHERE a.name = v.name;
-- Any aisle added by hand keeps its order, after the known ones.
UPDATE aisles SET position = position - 100 + 28 WHERE position >= 100;

CREATE FUNCTION pg_temp.move(from_aisle TEXT, to_aisle TEXT, names TEXT[]) RETURNS void AS $$
  UPDATE items SET aisle_id = (SELECT id FROM aisles WHERE name = to_aisle)
  WHERE lower(name) = ANY (SELECT lower(n) FROM unnest(names) n)
    AND aisle_id = (SELECT id FROM aisles WHERE name = from_aisle);
$$ LANGUAGE sql;

SELECT pg_temp.move('Sauces', 'Condiments', ARRAY[
  'Ketchup', 'Mustard', 'Yellow Mustard', 'Dijon Mustard', 'Wholegrain mustard', 'Mayonnaise',
  'Hot sauce', 'Sriracha', 'Bbq sauce', 'Ranch dressing', 'Caesar dressing', 'Salsa', 'Salsa verde',
  'Prepared horseradish', 'Tartar sauce', 'Wasabi', 'Sambal oelek', 'Sweet chili sauce',
  'Thai sweet chili sauce', 'Harissa', 'Gochujang', 'Balsamic glaze']);
SELECT pg_temp.move('Cans & jars', 'Condiments', ARRAY['Pickle', 'Sweet pickle relish', 'Pickled jalapeño']);
SELECT pg_temp.move('Sauces', 'Oil & vinegar', ARRAY[
  'Vinegar', 'White Vinegar', 'Distilled white vinegar', 'Red Wine Vinegar', 'White Wine Vinegar',
  'Balsamic Vinegar', 'Apple cider vinegar', 'Rice wine vinegar']);
SELECT pg_temp.move('Sauces', 'Breakfast & spreads', ARRAY[
  'Peanut Butter', 'Almond butter', 'Honey', 'Maple Syrup', 'Agave nectar']);
SELECT pg_temp.move('Sweets', 'Breakfast & spreads', ARRAY[
  'Jam', 'Orange marmalade', 'Apple butter', 'Chocolate hazelnut spread', 'Lemon curd']);
SELECT pg_temp.move('Pasta, rice & beans', 'Breakfast & spreads', ARRAY['Granola cereal', 'Rolled oat', 'Steel cut oat']);
SELECT pg_temp.move('Sauces', 'Produce', ARRAY['Minced Garlic']);
SELECT pg_temp.move('Sauces', 'Deli', ARRAY['Hummus']);
SELECT pg_temp.move('Sauces', 'Cans & jars', ARRAY['Cranberry sauce', 'Preserved lemon']);
SELECT pg_temp.move('Sweets', 'Frozen', ARRAY['Ice cream']);
SELECT pg_temp.move('Other', 'Frozen', ARRAY['Frozen peas', 'Ice']);
SELECT pg_temp.move('Other', 'Produce', ARRAY['Spinach']);
SELECT pg_temp.move('Other', 'Drinks', ARRAY['Coffee beans']);

SELECT pg_temp.move('Household', 'Cleaning', ARRAY[
  'Clorox Wipes', 'Glass Cleaner', 'Shower Cleaner', 'Toilet Bowl Cleaner', 'Toilet Wand Refills',
  'Scrub Daddy', 'Scrub Daddy Paste', 'Swiffer Duster Pads', 'Swiffer Sweeper Pads', 'Odo Ban Floor',
  'Carpet Deodorizer', 'Dishwasher Pods', 'Dishwashing Soap']);
SELECT pg_temp.move('Household', 'Laundry', ARRAY['Laundry Detergent', 'Oxi Clean', 'Odo Ban Laundry', 'Fabric Refresh']);
SELECT pg_temp.move('Household', 'Paper goods', ARRAY['Toilet Paper', 'Paper Towels', 'Flushable Wipes']);
SELECT pg_temp.move('Household', 'Personal care', ARRAY[
  'Body Wash', 'Shampoo', 'Conditioner', 'Razors', 'Shaving Cream', 'Toothpaste', 'Hand Soap']);
