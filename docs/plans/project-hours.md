# Projects page and hours per customer, project and task
Goal: see spent, paid and unpaid hours per customer, project and task, and a Projects page listing them.
Done when: `GET /api/hours` returns tracked/billable/paid/invoiced seconds per project and task, tested; `/projects` lists projects with hours; `/projects/[id]` shows the project's hours and each task's; customer list, customer page and task page show hours for owner and accountant; ui-check covers the new pages.
## Steps
- [x] API: `GET /api/hours` per (project, task) with tracked, billable, paid and invoiced seconds; integration test
- [ ] Web: Projects nav item and `/projects` list with hours
- [ ] Web: `/projects/[id]` with totals and per-task hours; todos page takes `?project=`
- [ ] Web: hours on customers list, customer page and task page
- [ ] ui-check: seed paid time, screenshot the new pages
## Decisions
## Follow-ups
