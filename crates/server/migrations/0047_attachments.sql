-- a further file a receipt, fixed asset or private item rests on, such as a contract, a memo or
-- the terms behind a useful life (ADR 0033)
CREATE TABLE attachment (
    id INTEGER PRIMARY KEY,
    receipt_id INTEGER REFERENCES receipt (id) ON DELETE CASCADE,
    asset_id INTEGER REFERENCES asset (id) ON DELETE CASCADE,
    private_item_id INTEGER REFERENCES private_item (id) ON DELETE CASCADE,
    label TEXT NOT NULL,
    -- content hash
    file TEXT NOT NULL,
    file_name TEXT,
    file_type TEXT NOT NULL,
    -- the attachment this one supersedes, which stays
    replaces INTEGER UNIQUE REFERENCES attachment (id),
    added_at INTEGER NOT NULL,
    -- none for an invoice moved over from its private item with no upload in the audit log
    added_by INTEGER REFERENCES user (id),
    CHECK ((receipt_id IS NOT NULL) + (asset_id IS NOT NULL) + (private_item_id IS NOT NULL) = 1)
) STRICT;
CREATE INDEX attachment_receipt ON attachment (receipt_id);
CREATE INDEX attachment_asset ON attachment (asset_id);
CREATE INDEX attachment_private_item ON attachment (private_item_id);

-- only anonymisation changes an attachment, and only its label and file name
CREATE TRIGGER attachment_fixed BEFORE UPDATE OF receipt_id, asset_id, private_item_id, file,
    file_type, replaces, added_at, added_by ON attachment
BEGIN SELECT RAISE(ABORT, 'an attachment never changes'); END;

CREATE TRIGGER attachment_kept BEFORE DELETE ON attachment
WHEN (SELECT status FROM receipt WHERE id = OLD.receipt_id) = 'booked'
    OR EXISTS (SELECT 1 FROM posting WHERE asset_id = OLD.asset_id)
    OR EXISTS (SELECT 1 FROM posting WHERE private_item_id = OLD.private_item_id)
BEGIN SELECT RAISE(ABORT, 'an attachment of a booked record is never deleted'); END;

-- the day an attachment counts in for retention and the year archive: the later of the day it
-- was added and its record's, which for a private item or fixed asset is its last booking
CREATE VIEW attachment_day AS
SELECT a.id, max(date(a.added_at, 'unixepoch'), coalesce(CASE
    WHEN a.receipt_id IS NOT NULL THEN (SELECT coalesce(r.date, date(r.created_at, 'unixepoch'))
        FROM receipt r WHERE r.id = a.receipt_id)
    WHEN a.private_item_id IS NOT NULL THEN max(
        coalesce((SELECT max(p.date) FROM posting p WHERE p.private_item_id = a.private_item_id), ''),
        coalesce((SELECT s.acquired FROM asset s WHERE s.private_item_id = a.private_item_id), ''))
    ELSE max(
        coalesce((SELECT max(p.date) FROM posting p WHERE p.asset_id = a.asset_id), ''),
        (SELECT s.acquired FROM asset s WHERE s.id = a.asset_id))
END, '')) AS day
FROM attachment a;

-- a private item's invoice becomes its first attachment, uploaded when and by whom the audit log
-- says, keeping its deletion and mirror state
INSERT INTO attachment (private_item_id, label, file, file_name, file_type, added_at, added_by)
SELECT i.id, CASE (SELECT value FROM setting WHERE key = 'language') WHEN '"en"' THEN 'Invoice'
    ELSE 'Rechnung' END, i.file, i.file_name, coalesce(i.file_type, 'application/pdf'),
    coalesce(u.at, i.created_at), u.user_id
FROM private_item i
LEFT JOIN audit u ON u.id = (SELECT max(id) FROM audit
    WHERE action = 'private_item.file' AND subject = 'private_item:' || i.id)
WHERE i.file IS NOT NULL ORDER BY i.id;
UPDATE deleted_file SET subject = 'attachment:' || a.id FROM attachment a
WHERE deleted_file.subject = 'private_item:' || a.private_item_id AND deleted_file.hash = a.file;
UPDATE mirror_file SET subject = 'attachment:' || a.id FROM attachment a
WHERE mirror_file.subject = 'private_item:' || a.private_item_id;
INSERT INTO mirror_pending (subject, due_at)
SELECT DISTINCT subject, unixepoch() FROM mirror_file WHERE subject LIKE 'attachment:%'
ON CONFLICT (subject) DO NOTHING;

DROP VIEW stored_file;
ALTER TABLE private_item DROP COLUMN file;
ALTER TABLE private_item DROP COLUMN file_name;
ALTER TABLE private_item DROP COLUMN file_type;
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
    UNION ALL SELECT 'attachment:' || id, file FROM attachment
) s
WHERE NOT EXISTS (SELECT 1 FROM deleted_file d WHERE d.subject = s.subject AND d.hash = s.hash);
