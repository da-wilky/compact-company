# Private item invoices in retention and mirror; EÜR Zeilen per form year
Goal: invoices of private items are mirrored and fall under retention like receipts; the EÜR shows the Zeilen of the year's form (#216).
Done when: a private item's invoice is copied to the mirror and leaves it when deleted; retention lists it in the last year it is booked in and holds it while a contributed asset needs it; the EÜR, the ELSTER view and the archive's accounts.csv show the 2026 Zeilen for 2026 on; all checks pass.
## Steps
- [x] mirror: private item invoices, queued on upload and delete, in resync
- [x] retention: private item invoices listed, held by a contributed asset, download refused once deleted
- [ ] tax: Zeilen per form year, texts without fixed line numbers
## Decisions
## Follow-ups
