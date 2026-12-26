-- How long a recipe takes, start to eating. NULL = nobody said: the app then shows no finishing time.
ALTER TABLE recipes ADD COLUMN IF NOT EXISTS minutes INTEGER CHECK (minutes BETWEEN 1 AND 1440);
