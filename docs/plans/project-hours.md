# Projects page and hours per customer, project and task
Goal: see spent, paid and unpaid hours per customer, project and task, and a Projects page listing them.
Done when: `GET /api/hours` returns tracked/billable/paid/invoiced seconds per project and task, tested; `/projects` lists projects with hours; `/projects/[id]` shows the project's hours and each task's; customer list, customer page and task page show hours for owner and accountant; ui-check covers the new pages.
## Steps
- [x] API: `GET /api/hours` per (project, task) with tracked, billable, paid and invoiced seconds; integration test
- [x] Web: Projects nav item and `/projects` list with hours
- [x] Web: `/projects/[id]` with totals and per-task hours; todos page takes `?project=`
- [x] Web: hours on customers list, customer page and task page
- [x] ui-check: seed paid time, screenshot the new pages
## Decisions
- "Paid" is time on an issued invoice whose amount due is ≤ 0; a part-paid invoice's time counts as unpaid — time cannot be split by money paid.
- "Unpaid" is billable minus paid, i.e. invoiced-not-paid plus not invoiced; non-billable time counts only as spent.
- Billable seconds use the entry's billable duration, not the invoice's rounding — the same figure the time page and "unbilled" show.
- Running timers are left out until stopped — their duration is not final.
- Time on a draft invoice counts as invoiced — billing already treats it as taken.
- One `GET /api/hours` with rows per (project, todo); pages sum by customer or project client-side — one endpoint serves every view.
- Hours are for owner and accountant only, like `/api/unbilled` — they reveal payments; staff see the Projects pages without hours.
- Projects nav item for owner and staff only — for the accountant it would push Receipts out of the phone bar; the accountant reaches projects from a customer's page.
- Project editing stays on the customer page — `ProjectForm` needs the customer, and the task asked for an overview.
## Follow-ups
- Todos page opened with `?project=` of an archived project: the filter applies but its select has no such option.
- `GET /api/hours` computes amount due per issued time invoice on every call; fine now, a stored paid flag if it grows slow.
