-- a discount is a percentage (decimal as text) or an amount in the minor unit, never both; a
-- line's amount reduces it in the direction of its sign, so a reversal keeps the same amount
ALTER TABLE document_line ADD COLUMN discount_percent TEXT;
ALTER TABLE document_line ADD COLUMN discount_amount INTEGER
    CHECK (discount_amount IS NULL OR (discount_amount > 0 AND discount_percent IS NULL));
-- a cancellation invoice has none of its own: it reverses its lines' share of the invoice's
ALTER TABLE document ADD COLUMN discount_percent TEXT;
ALTER TABLE document ADD COLUMN discount_amount INTEGER
    CHECK (discount_amount IS NULL OR (discount_amount > 0 AND discount_percent IS NULL));
