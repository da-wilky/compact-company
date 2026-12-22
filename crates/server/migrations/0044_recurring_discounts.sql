-- as on document and document_line (0043)
ALTER TABLE recurring_line ADD COLUMN discount_percent TEXT;
ALTER TABLE recurring_line ADD COLUMN discount_amount INTEGER
    CHECK (discount_amount IS NULL OR (discount_amount > 0 AND discount_percent IS NULL));
ALTER TABLE recurring_invoice ADD COLUMN discount_percent TEXT;
ALTER TABLE recurring_invoice ADD COLUMN discount_amount INTEGER
    CHECK (discount_amount IS NULL OR (discount_amount > 0 AND discount_percent IS NULL));
