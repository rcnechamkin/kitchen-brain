-- Photo receipts (WS3, sprint 2). A photo is uploaded, read locally (OCR), turned into a proposal
-- that a person checks, and only then confirmed into a normal receipt. Nothing here changes stock.
--
-- receipt_scans.image_path points into the Kitchen Brain volume (RECEIPT_IMAGE_DIR); it is NULL once the
-- photo has been deleted (on confirm or discard, or after the retention days). The OCR text and the
-- proposal stay with confirmed scans; discarded and expired scans lose both.
--
-- Rolling back to an older image: DROP TABLE receipt_scans;
--   ALTER TABLE receipts DROP CONSTRAINT receipts_format_check;
--   ALTER TABLE receipts ADD CONSTRAINT receipts_format_check CHECK (format IN ('text', 'kroger_json'));
--   (delete receipts with format = 'photo' first)   DELETE FROM _sqlx_migrations WHERE version = 33;
CREATE TABLE receipt_scans (
    id          UUID PRIMARY KEY,
    state       TEXT NOT NULL CHECK (state IN ('queued', 'reading', 'extracting', 'ready', 'failed', 'confirmed', 'discarded')),
    error       TEXT,
    image_path  TEXT,
    image_bytes INTEGER,
    image_sha256 TEXT,
    ocr_text    TEXT,
    ocr_ms      INTEGER,
    parse_ms    INTEGER,
    model_ms    INTEGER,
    -- off: no runner configured; skipped: the parse was clean; used / failed: the runner was asked
    model_state TEXT NOT NULL DEFAULT 'off' CHECK (model_state IN ('off', 'skipped', 'used', 'failed')),
    proposal    JSONB,
    receipt_id  UUID REFERENCES receipts(id) ON DELETE SET NULL,
    created_by  TEXT NOT NULL DEFAULT '',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    image_deleted_at TIMESTAMPTZ
);
CREATE INDEX receipt_scans_open ON receipt_scans (created_at DESC) WHERE state NOT IN ('confirmed', 'discarded');

ALTER TABLE receipts DROP CONSTRAINT receipts_format_check;
ALTER TABLE receipts ADD CONSTRAINT receipts_format_check CHECK (format IN ('text', 'kroger_json', 'photo'));

-- Which list line a purchase ticked (so an undo can untick it).
ALTER TABLE receipt_lines ADD COLUMN entry_id UUID;
