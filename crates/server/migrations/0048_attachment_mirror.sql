-- 0047 left a private item's invoice that was still waiting for the mirror without a copy.
INSERT INTO mirror_pending (subject, due_at)
SELECT 'attachment:' || a.id, unixepoch() FROM attachment a
WHERE a.private_item_id IS NOT NULL AND EXISTS (SELECT 1 FROM mirror_file)
  AND NOT EXISTS (SELECT 1 FROM mirror_file m WHERE m.subject = 'attachment:' || a.id)
ON CONFLICT (subject) DO NOTHING;
