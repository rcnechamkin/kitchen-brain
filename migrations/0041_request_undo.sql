-- What another program's add made (the line, its row version, what it looked like before), so that exact add, and
-- nothing else, can be taken back by its request id (POST /api/v1/inventory/undo).
ALTER TABLE applied_requests ADD COLUMN undo JSONB;
