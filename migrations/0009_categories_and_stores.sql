-- Categories: what kind of thing it is, whatever store it comes from ("Cleaning &
-- laundry", "Fridge & freezer"). Each aisle names the category its things are in;
-- an item can pick its own (items.category_id), else it follows its aisle, else Other.
-- Also: Target and Natural Grocers, and a main store kept in the database so renaming
-- a store in the app never breaks voice.

CREATE TABLE categories (
    id       UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name     TEXT NOT NULL UNIQUE,
    position INTEGER NOT NULL
);

INSERT INTO categories (name, position) VALUES
  ('Fresh', 0), ('Fridge & freezer', 1), ('Dry goods', 2), ('Snacks & sweets', 3), ('Drinks', 4),
  ('Cleaning & laundry', 5), ('Paper goods', 6), ('Health & body', 7), ('Pets', 8), ('Other', 9);

ALTER TABLE aisles ADD COLUMN category_id UUID REFERENCES categories(id) ON DELETE SET NULL;
ALTER TABLE items  ADD COLUMN category_id UUID REFERENCES categories(id) ON DELETE SET NULL;

UPDATE aisles a SET category_id = c.id
FROM (VALUES
  ('Produce', 'Fresh'), ('Bakery', 'Fresh'),
  ('Deli', 'Fridge & freezer'), ('Meat', 'Fridge & freezer'), ('Seafood', 'Fridge & freezer'),
  ('Dairy', 'Fridge & freezer'), ('Frozen', 'Fridge & freezer'),
  ('Pasta, rice & beans', 'Dry goods'), ('Cans & jars', 'Dry goods'), ('Sauces', 'Dry goods'),
  ('Condiments', 'Dry goods'), ('Oil & vinegar', 'Dry goods'), ('Spices', 'Dry goods'), ('Baking', 'Dry goods'),
  ('Breakfast & spreads', 'Dry goods'), ('Natural foods', 'Dry goods'),
  ('Snacks', 'Snacks & sweets'), ('Sweets', 'Snacks & sweets'),
  ('Drinks', 'Drinks'), ('Beer & wine', 'Drinks'),
  ('Cleaning', 'Cleaning & laundry'), ('Laundry', 'Cleaning & laundry'), ('Household', 'Cleaning & laundry'),
  ('Paper goods', 'Paper goods'),
  ('Personal care', 'Health & body'), ('Pharmacy', 'Health & body'),
  ('Pets', 'Pets'), ('Other', 'Other')
) AS v(aisle, category)
JOIN categories c ON c.name = v.category
WHERE a.name = v.aisle;

-- Stores: tidy positions, add the new two at the end, and mark the main one.
ALTER TABLE lists ADD COLUMN is_default BOOLEAN NOT NULL DEFAULT false;
CREATE UNIQUE INDEX lists_one_main ON lists (is_default) WHERE is_default;

UPDATE lists l SET position = r.n
FROM (SELECT id, (row_number() OVER (ORDER BY position, name) - 1)::int AS n FROM lists) r
WHERE r.id = l.id;
INSERT INTO lists (name, position) SELECT 'Target', COALESCE(max(position), -1) + 1 FROM lists ON CONFLICT (name) DO NOTHING;
INSERT INTO lists (name, position) SELECT 'Natural Grocers', COALESCE(max(position), -1) + 1 FROM lists ON CONFLICT (name) DO NOTHING;
UPDATE lists SET is_default = true
WHERE id = (SELECT id FROM lists ORDER BY (name = 'Fred Meyer') DESC, position LIMIT 1);
