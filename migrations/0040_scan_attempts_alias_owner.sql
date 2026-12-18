-- S2 review fixes (sprint/s2-fix-kb). Number 0040 is the next free one after the pre-assigned ranges.
--
-- receipt_scans.attempts: how many times the background reading was started for this scan. `scan::resume` gives up on a
-- scan that has been started MAX_TRIES times and is still unfinished (the process was killed each time), so one bad
-- photo cannot crash-loop the server at every boot.
-- receipt_aliases.receipt_id: the receipt whose "Remember this next time" CREATED the alias. Taking that receipt back
-- (undo) deletes exactly those aliases. An alias that already existed keeps its owner (NULL = made by hand or before).
--
-- Rolling back to an older image: ALTER TABLE receipt_aliases DROP COLUMN receipt_id;
--   ALTER TABLE receipt_scans DROP COLUMN attempts;   DELETE FROM _sqlx_migrations WHERE version = 40;
ALTER TABLE receipt_scans ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE receipt_aliases ADD COLUMN receipt_id UUID REFERENCES receipts(id) ON DELETE SET NULL;
