-- Changes asked for by other programs (Kern's assistant, a Shortcut) carry a
-- request id chosen by the caller. The first time an id is seen the change is
-- made and its reply kept here; the same id again gets the same reply and
-- changes nothing, so a retry after a timeout can never log a second run-out
-- or purchase. Rows older than 30 days are dropped as new ones arrive.
CREATE TABLE applied_requests (
    request_id TEXT PRIMARY KEY,
    request    JSONB NOT NULL,   -- the body as received; the same id with another body is refused
    reply      JSONB NOT NULL,
    at         TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX applied_requests_at ON applied_requests (at);

-- Stock changes made through that route are logged as coming from the assistant.
ALTER TABLE item_events DROP CONSTRAINT item_events_source_check;
ALTER TABLE item_events ADD CONSTRAINT item_events_source_check
    CHECK (source IN ('voice', 'app', 'pantry', 'assistant'));
