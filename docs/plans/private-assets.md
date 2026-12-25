# Private Wirtschaftsgüter mit betrieblicher Nutzung
Goal: a privately owned device used partly for the business books its business share of depreciation each finished year, expense against Privateinlagen; optionally it, or any asset, is contributed after the books start.
Done when: the test laptop (1.440 €, 03/2026, 3 years, 30 % from 08/2026, 45 % from 04/2027) yields 60 / 198 / 216 / 36 €; a year can't be closed while its share is unbooked; private items are in neither the asset register nor the AVEÜR; an asset can be contributed with an Einlagewert and a remaining life in months; fmt, clippy, tests and svelte-check pass; ui-check screens look right.
## Steps
- [x] Docs: ADR 0032, GLOSSARY, PLAN.md
- [x] Private items: migration, schedule, API, booking with "Abschreibung buchen", closing check, file, archive
- [x] Einlage: life in months, contributed assets booked against Privateinlagen, contributing a private item
- [x] UI: private items and contributions on the assets page (one commit for both, as they share the page)
- [ ] Review
## Decisions
- Own tables `private_item` and `private_item_share`, not a flag on `asset`: keeps them out of the register, AVEÜR, receipt lines and disposals without exclusions.
- Expense on the seeded role `expenses` (SKR04 6300 / SKR03 4900), which already counts on the app's `OtherExpenses` (Zeile 61 of the 2026 form): no new account.
- Each year rounded on its own; the business shares need not sum to anything, unlike an asset's depreciation.
- A change to a booked or closed year is refused (`private_item_booked`) rather than reversed and rebooked: matches assets, where postings are never reversed by hand.
- Shares in whole percent, 0–50; above 50 refused with a hint to contribute (R 4.2 Abs. 1 Satz 4 EStR).
- Invoice as a file on the item, replaceable until something is booked; in `stored_file` and in the archive of each year with a Nutzungseinlage.
- The contribution posting is booked with its year's depreciation, not when registered, so a contributed asset stays editable and deletable like any other until then.
- The § 6 Abs. 1 Nr. 5 cap is enforced only for a contributed private item, whose purchase the app knows; other contributions take the Einlagewert as entered.
- Asset input takes `life_months`; the UI still asks for years for purchases and months for contributions.
- The UI computes the suggested Einlagewert itself with the server's formula; the server checks it.
## Follow-ups
- The app labels EÜR lines with the 2025 numbers; the 2026 form renumbered them (Kennzahlen unchanged), e.g. Übrige 60 → 61, Kfz-Nutzungseinlage 71 → 72, Einlagen 107 → 108, GWG 36 → 37 (also in `assets.low_value_total`). Key the lines on the Kennzahl or the form year.
- Retention and mirror don't know private item invoices yet: they are kept as long as the item exists and are not mirrored.
