# Focus of <project | line> <NAME>

**Level:** line
**State:** active

Read the anchor whole at the start of every session, after every compaction, and before every
ticket, verdict, or closing plan. Every directive is the PO's words. The project file is
shared by every PM; a line file is written only by that line's PM. See `references/focus-log.md`.

## Objective

> «<the PO's exact words>» (YYYY-MM-DD, D-1)

## Non-goals

- <what this project or line will not do, in the PO's words>

## Directives in force

| Id | Kind | Scope | Human's words | Date | Supersedes | Status | Caduca |
|---|---|---|---|---|---|---|---|
| D-1 | objective | line | «...» | YYYY-MM-DD | — | in force | — |
| D-2 | constraint | line | «...» | YYYY-MM-DD | — | in force | — |
| D-4 | nuance | T-07 | «...» | YYYY-MM-DD | D-3 | in force | ticket:T-07 |

One directive per row; never append a decision inside another row's cell.
Supersedes: the ids this row makes obsolete, or `—` after checking the directives in force. Each
id named is marked `superseded by` this row and moves to `## Archived` in the same edit.
Caduca (optional; a table without it reads as `—`): `ticket:<ID>` (expires when the ticket is
`closed`/`dropped` in STATUS), `pr:<N>` (merged or closed PR), `fecha:YYYY-MM-DD` (end of that
day, Chile time) or `—` (durable). A fulfilled condition moves the row to `## Archived` with
Status `expired (<condición>, <fecha>)`; if STATUS or the PR cannot be read, it stays put.
Kinds: `objective`, `constraint`, `nuance` (the default), `decision`.
Statuses: `in force`, `superseded by D-<n>`, `suspended by D-<n>`, `executed (<report>)`,
`expired (<condición>, <fecha>)` (under `## Archived` only).
Scopes: this file's level, or narrower (a ticket, a lane). Wider goes to the wider file.
States: `active`, `paused`, `closed (YYYY-MM-DD)`. An epic's objective lives in its EPIC.md.

## Open questions to the human

- <contradiction or ambiguity the PM asked about; nothing changes until it is answered>

## Archived

| D-3 | nuance | T-07 | «...» | YYYY-MM-DD | — | superseded by D-4 | — |

<superseded directives, executed one-shot authorizations, and nuances that only governed how a
closed ticket was done (a product rule decided at a STOP stays in force after its ticket closes)
(`executed (<report>)`), moved here unchanged; never summarized>
