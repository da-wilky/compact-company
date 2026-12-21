# Line and global discounts
Goal: quotes, order confirmations and invoices take a discount per line and on the whole document, as a percentage or an amount, correct in VAT, EÜR and XRechnung.
Done when: discounts are stored, validated, copied to follow-ups and reversed by cancellations (pro rata, last one takes the remainder); totals, VAT per rate and booking use the discounted net; e-invoices carry line (BG-27) and document allowances (BG-20, one per VAT rate) and pass KoSIT; built-in and swilk layouts show them at layout schema 2; the editor sets them; tests cover it.
## Steps
- [x] Storage and API: discount columns on lines and documents, input, validation, copy to follow-ups and reversals; no negative unit prices
- [x] Computation: line nets after line discount, global discount split per VAT rate, cancellation share; layout data schema 2; tests incl. booking
- [x] E-invoice: line and document allowances; sample data with discounts; KoSIT passes
- [x] Built-in layouts render discounts
- [ ] Web: editor inputs and totals; ui-check screen
- [x] swilk layout (corporate-design) renders discounts
- [x] Docs: ADR, ADR 0019 amendment, glossary, plan
## Decisions
- Layout data schema goes to 2 (user) — a layout that ignores the discount would print a legally incomplete invoice.
- Cancelling lines of an invoice with a global discount reverses their pro-rata share of it; the cancellation of the last open lines takes the rounding remainder (user).
- Discounts are netted into revenue per VAT rate, no separate account — § 277 Abs. 1 HGB, § 22 Abs. 2 Nr. 1 UStG (docs/legal-sources.md).
- swilk layout edited in corporate-design (schema 2, discount rows), checked with `sample --layout` for every kind and § 19; not committed or uploaded there, that stays with the owner.
- Discount input is one field: `10 %` is a percentage, a plain number an amount; fewer controls per line than a type switch.
- A partial invoice starts without the document discount: it is an advance on part of the work, and the final invoice carries the discount.
## Follow-ups
- Recurring invoices take no discounts yet.
- UStAE 14.5 Abs. 19 not read (could not be fetched); listed under "Not yet checked" in docs/legal-sources.md.
- Skonto (discount for early payment, § 17 UStG correction) as its own feature.
- Uploaded layouts must be re-uploaded for schema 2, including swilk's from corporate-design pdf/compact-company/.
