-- What another program's add made (the line, its row version, what it looked like before), so that exact add, and
-- nothing else, can be taken back by its request id (POST /api/v1/inventory/undo).
-- IF NOT EXISTS: going back to the image from before this file means deleting its _sqlx_migrations row (that image
-- won't start otherwise); the column stays, and this runs again on the way forward.
ALTER TABLE applied_requests ADD COLUMN IF NOT EXISTS undo JSONB;
