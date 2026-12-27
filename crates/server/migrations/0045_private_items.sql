CREATE TABLE private_item (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    -- ISO date
    acquired TEXT NOT NULL,
    -- EUR cents it cost, VAT included
    cost INTEGER NOT NULL CHECK (cost > 0),
    life_years INTEGER NOT NULL CHECK (life_years BETWEEN 1 AND 50),
    -- the invoice, kept as proof
    file TEXT,
    file_name TEXT,
    file_type TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

-- the business share from a month until the next entry; 0 % before the first
CREATE TABLE private_item_share (
    private_item_id INTEGER NOT NULL REFERENCES private_item (id) ON DELETE CASCADE,
    -- YYYY-MM
    month TEXT NOT NULL,
    percent INTEGER NOT NULL CHECK (percent BETWEEN 0 AND 50),
    PRIMARY KEY (private_item_id, month)
) STRICT;

ALTER TABLE posting ADD COLUMN private_item_id INTEGER REFERENCES private_item (id);
CREATE INDEX posting_private_item ON posting (private_item_id);

DROP VIEW stored_file;
CREATE VIEW stored_file AS
SELECT subject, hash FROM (
    SELECT 'document:' || id AS subject, pdf AS hash FROM document WHERE pdf IS NOT NULL
    UNION ALL SELECT 'document:' || id, xml FROM document WHERE xml IS NOT NULL
    UNION ALL SELECT 'receipt:' || id, file FROM receipt WHERE file IS NOT NULL
    UNION ALL SELECT 'bank_import:' || id, file FROM bank_import
    UNION ALL SELECT 'year:' || year, archive FROM year_archive WHERE archive IS NOT NULL
    UNION ALL SELECT 'layout:' || layout_id, hash FROM layout_file
    UNION ALL SELECT 'package:' || namespace || '/' || name || ':' || version, hash FROM package
    UNION ALL SELECT 'process:' || id, data FROM process_version
    UNION ALL SELECT 'process:' || id, pdf_de FROM process_version
    UNION ALL SELECT 'process:' || id, pdf_en FROM process_version
    UNION ALL SELECT 'private_item:' || id, file FROM private_item WHERE file IS NOT NULL
) s
WHERE NOT EXISTS (SELECT 1 FROM deleted_file d WHERE d.subject = s.subject AND d.hash = s.hash);
