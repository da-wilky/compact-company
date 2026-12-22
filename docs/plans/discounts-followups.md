# Discounts follow-ups
Goal: recurring invoices take discounts, UStAE 14.5 Abs. 19 is checked and the docs match it, partial invoices never get a negative price.
Done when: a recurring invoice's line and document discounts reach every draft it makes; legal-sources quotes UStAE 14.5 Abs. 19 and ADR 0031/0019 and code comments give the reason it supports; a partial invoice from a quote whose VAT group nets negative has quantity -1 and a positive price; tests cover both.
## Steps
- [x] UStAE 14.5 Abs. 19 in legal sources; ADR 0031, ADR 0019 and comments give the corrected reason
- [x] Partial invoice advance lines credit a negative VAT group by quantity, not price
- [ ] Recurring invoices store and draft line and document discounts
- [ ] Web: recurring invoice editor takes the discounts
## Decisions
- Layouts must still show discounts, schema 2 stays (owner): the e-invoice carries them as allowances, so the PDF shows the same figures; UStAE 14.5 Abs. 19 does not require it for a discount already deducted from the net.
## Follow-ups
