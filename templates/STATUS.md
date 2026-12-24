# Status of epic <NAME>

**Closing plan:** `CLOSING-PLAN.md` (if any). Tickets marked «deferred» are not worked on.

The board is derived: nobody edits a row by hand. The `Lane` column holds the mailbox
responsible for the row (its buzón); the column name stays as it is for live boards.
- States: `pending` → `in progress` → `reported` → (`returned` → `in progress` →) `closed`.
- `pending`, `in progress`, `reported` and `closed` come from the receipts and `origin/main`; the
  supervisor sets `deferred`, `dropped` or `returned` with `relay status marcar`.

| Ticket | Lane | Depends on | State | Agent | Report | Updated |
|---|---|---|---|---|---|---|
| T-01 short title | PM-alfa | — | pending | — | — | YYYY-MM-DD HH:MM |
| T-02 short title | PM-beta | T-01 closed | pending | — | — | YYYY-MM-DD HH:MM |
