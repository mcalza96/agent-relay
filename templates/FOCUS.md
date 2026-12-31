# Focus of <project | epic> <NAME>

**Level:** project
**State:** active
**Reviewed:** YYYY-MM-DD (D-0)

Read the anchor whole at the start of every session, after every compaction, and before every
ticket, verdict, or closing plan. Every directive is the PO's words. The project file is
shared by every epic; only the supervisor writes focus files. See `references/focus-log.md`.
`**Reviewed:**` is the project file's review mark: `relay focus archivar <gestion> --revisado`
rewrites it as `**Reviewed:** AAAA-MM-DD (D-<n>)`, where `<n>` is the largest numeric directive id
in the file, even when no row moves. When 10 or more in-force project rules are newer than that
`<n>`, `relay ancla` says so at the top so the supervisor proposes to the owner which ones to
archive.

## Objective

> «<the PO's exact words>» (YYYY-MM-DD, D-1)

## Non-goals

- <what this project or epic will not do, in the PO's words>

## Directives in force

| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |
|---|---|---|---|---|---|---|---|
| D-1 | objective | project | «...» | YYYY-MM-DD | — |  | in force |
| D-2 | constraint | project | «...» | YYYY-MM-DD | — |  | in force |
| D-4 | nuance | T-07 | «...» | YYYY-MM-DD | D-3 |  | in force |

One directive per row; never append a decision inside another row's cell.
Supersedes: the ids this row makes obsolete, or `—` after checking the directives in force. Each
id named is marked `superseded by` this row and moves to `## Archived` in the same edit.
Kinds: `objective`, `constraint`, `nuance` (the default), `decision`.
Statuses: `in force`, `superseded by D-<n>`, `suspended by D-<n>`, `executed (<report>)`.
When (optional column, before Status): empty or `—` means always; `ticket` means the rule only
shows whole when creating a ticket (`relay ancla` names its id, `relay focus reglas <gestion>
ticket` prints it, and `relay status alta` shows it once per mailbox since its last anchor).
Scopes: this file's level, or narrower (a ticket). Wider goes to the wider file.
States: `active`, `paused`, `closed (YYYY-MM-DD)`. An epic's objective lives in its EPIC.md.

## Open questions to the human

- <contradiction or ambiguity the supervisor asked about; nothing changes until it is answered>

## Archived

| D-3 | nuance | T-07 | «...» | YYYY-MM-DD | — | superseded by D-4 |

<superseded directives, executed one-shot authorizations, and nuances that only governed how a
closed ticket was done (a product rule decided at a STOP stays in force after its ticket closes)
(`executed (<report>)`), moved here unchanged; never summarized>
