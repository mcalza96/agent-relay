# Focus: the objective survives the context

The supervisor's context is compacted or restarted many times over an epic. Each compaction keeps
the recent turns and summarizes the old ones, so the latest message weighs the most. A nuance the
human adds at the end of a turn («keep A, but adjust B») is still fresh when the summary is written,
and the original objective A is already a line in the summary. After the compaction the supervisor
reads B as the new directive. After three compactions the epic is building something the human
never asked for, and every step looked reasonable.

The fix is the same as for the board: what must survive goes in a file, not in the supervisor's
memory. The focus files (`focus/`, template in `templates/FOCUS.md`) hold the objectives and the
directives in force, and the supervisor re-reads them instead of trusting its summary.

## The anchor

Each focus file is an anchor: the objective of its level, the non-goals, and the directives in
force. It is short (it must fit in one screen) and the supervisor reads it whole at every
re-anchor point.

- The objective is the human's words, quoted verbatim, with the date. The supervisor never
  paraphrases it, because a paraphrase written after a compaction carries the drift into the file.
- **Only the human changes the objective**, by saying so explicitly. The supervisor may propose a
  change; it writes it only after the human confirms.
- Writing «the current objective» from scratch at the end of every turn is the failure mode, not
  the fix: the supervisor would copy its drifted understanding into the file every turn. The anchor
  is carried forward unchanged unless the human changed it.
- The history of why a directive exists is the directive itself (the human's words and the date)
  plus git. There is no per-turn log: nothing re-reads it, and it grows without bound.

## Classify every steering message

When the human steers, the supervisor classifies the message before acting on it and writes it as
a directive (`D-<n>`) with the human's words quoted:

| Kind | Meaning | Effect on the anchor |
|---|---|---|
| `objective` | Replaces or changes what the project or epic is for | New objective; the old one is marked `superseded by D-<n>` |
| `constraint` | Something that must or must not happen, under the same objective | Added to the directives in force |
| `nuance` | A refinement of how to do part of the work | Added, scoped to the part it refines (a ticket) |
| `decision` | The answer to a STOP point or a question | Added, linked to the ticket |

- **The default is `nuance`.** A message is an `objective` change only when the human says so, or
  confirms it when asked.
- **When a message contradicts the anchor, ask; don't pick.** One line: «D-4 says X; this says Y.
  Does Y replace D-4, or apply only to T-07?» Until the human answers, the anchor stays as it is.
- **Every new row says what it makes obsolete.** Before writing a directive, the supervisor reads
  the ones in force at its scope and fills `Supersedes` with the ids the new one contradicts or
  replaces, or `—` after checking there are none. In the same edit each id named is marked
  `superseded by D-<n>` and moved to `## Archived`, so the anchor only holds what is in force.
  The lint flags an empty `Supersedes`, an id named there that is still in force, a superseded
  row left in the anchor, and a table without the column. Why: the rule used to be «supersedes
  only by naming it», which depended on the supervisor remembering to look; one line held 121
  directives in force and 2 superseded.
- **Level: the default is the narrowest one, the epic.** A message goes to the project file only
  when the PO says so, or confirms it when asked. A message that contradicts a wider level is a
  question to the PO, never an epic directive that overrides it.

## When the supervisor writes and re-reads

- **Re-read the anchor whole:**
  - at the start of every session, before answering anything;
  - right after a compaction, before the next action (the summary is not the anchor);
  - before writing or splitting a ticket, before a verdict, and before a closing plan.
- **Write when the human steers**, in the same turn: the directive, in their words, with the command
  `relay focus agregar <gestion> --epic <epica> --palabras "<texto>"` (or `--proyecto` when the
  owner said so), which appends the row with the next global number — and archives what it replaces
  with `--reemplaza "D-1, D-2"`. That command, not a hand-written row, is how a rule gets written.
- **Right after a compaction, before following the summary, note what the owner said and it is not yet written down:** compare the owner's instructions the summary carries against the focus, and write any that are missing there, in the owner's verbatim words, with `relay focus agregar`, as the anchor's fixed line that names the last one already recorded reminds you to do before anything else.
- **Claim every id, never pick it, but do not write with `claim`.** `relay focus claim D` only
  shows the next number, without reserving it (solo muestra el siguiente número, sin reservarlo):
  two sessions can receive the same one, so its output is never copied into a hand-written row.
  The number is taken by `relay focus agregar` when it writes, under the gestion lock; a ticket
  or migration number still comes from `relay focus claim` (`claim SIM`, or
  `claim migracion --files 'db/migrations/*.sql'`). Picking "max + 1" by hand let two sessions
  take the same id four times in one day.
- **Lint after writing.** `relay focus check focus/` prints one `FLAG <archivo>: …` line per
  finding — an anchor over `60` lines or `12000` bytes (`--max-anchor-lines`/`--max-anchor-bytes`,
  defaults `60`/`12000`; the measure never counts `ticket`-only rows, and in an `EPIC.md` it counts
  only the objective and the in-force rows, so plan prose does not count — the same measure
  `relay ancla` flags), directive ids that repeat, zero or several objectives in force, and
  `decisiones/` files in force newer than the newest directive that no row cites — and exits
  `0` whether it flagged anything or not. Exit `2` is only a usage error (a missing path, an
  unknown flag; `--stale-days` was removed: there is no staleness window). Read the `FLAG`
  lines: the exit code never carries the verdict.
- **Check before acting.** If the next step doesn't serve the objective, or breaks a directive in
  force, the supervisor says so and asks instead of doing it.

## Keep the anchor small: split, never summarize

The supervisor loads its anchor at the start and after every compaction, so its size is paid again
and again. When it grows, the tempting fix is to summarize it. Don't: a summary replaces the
human's words with the session's, and that is exactly the drift the anchor exists to stop. Split
and classify instead:

- **One directive per row.** Never append a new decision inside another row's cell. Each `D-<n>`
  gets its own row with its own kind, scope, date and status, so it can be found, superseded and
  archived on its own. The lint flags a row longer than 1,500 characters.
- **A status on every row:** `in force`, `superseded by D-<n>`, `suspended by D-<n>`, or
  `executed (<report or commit>)`.
- **Ticket-only rules carry `When: ticket`** (optional column before Status; empty or `—` means
  always): `relay ancla` prints only their ids plus `relay focus reglas <gestion> ticket`, and
  `relay status alta` shows them whole the first time a mailbox creates a ticket since its last
  anchor. An unknown `When` value is flagged by `relay focus check` and treated as always.
- **One-shot authorizations are archived when executed.** «Yes, apply migration 120», «yes, push
  only the cron», «yes, run the probe»: once the one-shot's report is verified, the row becomes
  `executed (<report>)` and moves to `## Archived` in the same turn. Its record is the report; in
  the anchor it guides nobody.
- **Each directive lives in the file of what it governs.** A decision about an epic goes to that
  epic's `EPIC.md`; one for everything goes to `PROJECT.md` once the PO confirms. Writing every
  decision in one file makes every reader load all of them.
- Move superseded directives to `## Archived` at the end; everything from `## Archived` down is
  never printed. The words move unchanged.
- **The review of the project file is marked, not guessed.** `relay focus archivar <gestion>
  --revisado` writes `**Reviewed:** AAAA-MM-DD (D-<n>)` in the header of `PROJECT.md` — `<n>` the
  largest numeric directive id in the file — in the same single write as any row moves, and even
  when nothing moves; `--dry-run` writes neither the moves nor the mark, and a plain
  `archivar` leaves the mark untouched. When `PROJECT.md` holds 10 or more in-force rules with a
  number greater than that `<n>` (without the line, `<n>` is `0`; archived rules and ids without a
  number, like `D-PO1`, never sum), `relay ancla` says so at the top, next to the warnings that
  are not format notices: how many there are, that the supervisor proposes to the owner which ones
  to archive, and the `relay focus archivar <gestion> --revisado` command. The notice clears when
  the mark is written, even if no row was archived: marking is the review, archiving is the
  owner's choice.
- La poda cubre también `decisiones/`: cada archivo lleva `estado:` (vigente | cumplida | reemplazada | temporal | mixta), `reemplazada-por:` cuando corresponde y `caduca:` en las temporales. De eso, `relay focus check` solo marca las decisiones `vigente` posteriores a la directiva más nueva sin fila que lo cite (`FLAG <archivo> (<fecha>) sin fila que lo cite`); el resto de la poda lo verifica el PO, no el comando.
- **A closed ticket does not retire its decisions.** «Minimum order 100 USD», answered at a STOP
  point, governs the product long after that ticket closes: it stays `in force`. Only what ended
  with the work is archived: an executed authorization, or a nuance about how to do that one ticket
  («run the suite once»). When unsure, it stays `in force`: a heavy anchor costs tokens, a hidden
  rule costs drift.
- If what remains still doesn't fit (more than 60 lines or 12 KB, `--max-anchor-lines`,
  `--max-anchor-bytes`), `relay focus check` prints `FLAG <archivo>: anchor is <n> lines/bytes (max ...)`
  and still exits `0`. El trabajo tiene demasiados frentes abiertos: rule 7 applies. The size is
  the one measure both commands share: `ticket`-only rows do not count anywhere (they never print
  whole in the anchor), and an `EPIC.md` counts only its objective and its in-force rows — hundreds
  of lines of epic plan with a handful of rules is not an oversized anchor.

Measured in one project, 2026-11-02: one anchor held 67 lines but 29 KB, because one row had
grown to 17 KB with 47 decisions appended to its cell; 13 of them were executed one-shot
authorizations (8.7 KB). The line-count limit never fired.

## Two levels: project and epic

```
focus/
  PROJECT.md          Level: project   the PO's objective, directives for every epic
<gestion>/epic-x/EPIC.md   Level: epic   the epic's objective and standing directives
```

- **Project.** The objective of the whole project and the directives every epic obeys («never
  touch the billing schema», «tests stay under 60 s»). It changes rarely.
- **Epic.** The epic's mandate across tickets. It outlives them, and it is the same file where the
  tickets are born.
- There is no line level: `focus/lines/` is ignored, and its directives live in the epic's
  `EPIC.md`.
- **The epic file has one writer: the supervisor.** `PROJECT.md` is shared: the supervisor
  appends a row there only after the PO confirmed it belongs there, re-reads the file right before
  writing, and never edits a row it did not write.
- **States:** `active`, `paused`, `closed (YYYY-MM-DD)`. Only the PO pauses or closes an epic.
- **Devs and subagents never read or write the focus files.** What a dev needs from the objective
  is already in its ticket, written by the supervisor (`parent-focus.md`).

## Resultados de la épica

An `EPIC.md` may carry a `## Resultados` section: what must be true to call the epic achieved,
as a table `| Id | Resultado | Estado | Evidencia |` where `Estado` is `no cumple`, `cumple`
or `retirado`
and everything starts at `no cumple`. Only the owner retires a result: solo el dueño retira un resultado.
It changes only with evidence:
`relay focus resultado <EPIC.md> <Id> cumple --evidencia "<texto>"` marks a row (without
evidence it is rejected; `no cumple --evidencia "<motivo>"` sends it back, and
`retirado --evidencia "<motivo>"` withdraws it, likewise with its motive), and a `|` inside the
evidence is written `\|` so the table does not break. `relay focus resultados <gestion> [<epica>]`
prints, per epic, how many rows are `cumple` and lists the missing ones (`--json` for machines);
`retirado` rows are not counted in the total nor listed among the missing, and are shown
apart with their motive only when there is some; an epic without the section is omitted
without error. `relay focus check` flags a repeated id,
an unknown state, or a `cumple` or `retirado` with no evidence.

A ticket says which results it contributes to in its header, with the same shape as
`**Depende de:**`: `**Aporta a:** <R-id>` (one or several ids separated by comma). At launch the
program reads those rows, at that moment, from the `## Resultados` of the ticket's own epic and
puts the id and the literal text of each into the dev's encargo — never a summary, never a copy
written in the ticket; an id that no longer exists is named «no encontrado» and stops nothing.
A `retirado` row is named in the encargo with only its id, that it is retirado and its motive,
with the instruction not to implement it; its result text is not included. The encargo
also says the scope is the ticket's (which may cover only part of a result) and that
a contradiction between ticket and result is noted in the report, quoting both phrases. Without
the header, or without the section, the encargo is unchanged. `relay status alta` warns, without
refusing, when the epic has results and the ticket names none, names one that does not exist,
names one that already `cumple`, or names one that is `retirado`; when every result of the epic
is `retirado` it does not warn that the ticket names none.

## Make the re-read mechanical where the runtime allows it

«Re-read after compaction» is a rule the supervisor forgets for the same reason it forgets the
objective. Where the runtime can inject text into the context, let it:

- **Claude Code:** `relay ancla` on `SessionStart`, without `matcher`, so it also fires after
  every compaction. The hook is installed by `relay install <proyecto>`, which writes it in
  `.claude/settings.local.json` (the per-machine file, untouched shared settings) in the
  no-console form Claude Code documents: `"command": "<skill>/bin/relay"` plus
  `"args": ["ancla", "${CLAUDE_PROJECT_DIR}"]`, next to the `buzon-relay` plugin keys and
  without duplicating it on a second run or touching other hooks or keys. (A single quoted
  shell line would lose its backslashes on Windows, where the hook runs in Git Bash.) The
  older one-line form `<skill>/bin/relay ancla "$CLAUDE_PROJECT_DIR"` is still recognized as
  installed, in both install and check, so existing setups are not duplicated. A hook under
  a `startup`-only `matcher` does not count as installed, because it never fires after
  compaction: install takes that hook out of its group (neighbours and their matcher
  untouched) and writes the fresh no-matcher group instead. `relay install
  <proyecto> --check` says when the hook is missing, points at a binary that no longer
  exists, or sits under a matcher that never fires after compaction, and exits `1`, the
  same code it uses when the plugin is missing.
  `relay ancla` is the ONLY entry that formats and prints an anchor: missing-file and
  paused-epic warnings first — and, with them at the top, the review notice when 10 or more
  in-force project rules are newer than the `**Reviewed:**` mark (see «The review of the project
  file is marked, not guessed») — then the project objective, the epic objective when `--epic`
  names it, and the directives in force by kind (`objective`, `constraint`, `decision`,
  `nuance`, any other value last; newest first inside each kind), one per line as
  `- D-51 (ámbito): texto` without the table columns (rows whose status is not `in force`
  never print, and an `objective` row whose text already appears in the shown objective of
  its own file is not repeated). No directive is cut in half: the ones that do not fit are
  named at the end by id, with the path of the file to read them in. The whole output never
  exceeds 9.500 caracteres (caracteres, no bytes, newline included), under the 10.000 that
  Claude Code accepts from a hook before keeping only a preview. Up to 400 characters are
  reserved for the bounded `[pendientes]` block before directives take space, so it still
  shows its first lines when the anchor is crowded. One line names the other
  `epic-*/EPIC.md` files that hold in-force rows, with their counts and how to read them
  (`relay ancla <proyecto> --epic <épica>`); the included epic is not named there. The
  format notices (`[focus] … is ignored`, `[ancla]`) are not focus: they go after
  everything else, only if they fit, and their coming or going never re-delivers the
  anchor on a wake. Missing files or a paused epic come back as `[focus]` warnings, never
  as a failure.

- **Other runtimes:** use their session-start or pre-compaction hook if they have one, running
  `relay ancla <proyecto> --epic <epic>`. If there is none, put in the supervisor's system prompt or
  project instructions the order to run that command first and to read what it prints. On opencode
  the common despertar delegates to the same command, so the NUDGE turns get the very same anchor.
  That instruction survives compaction because it is not part of the conversation.

## What was removed, and why

v0.5 to v0.7 added a session-to-line binding, a line level and a per-turn log. One project used
them for a week:

- The sessions ran in a runtime without hooks; the only hooked chat was the PO's, which spans
  several epics. It ended up bound to two of them, and every unbound chat was told to bind on
  every prompt.
- `focus/epics/` held 2 files for 8 real epics, repeating what each `EPIC.md` already said. The
  epic level is `EPIC.md` itself, never a copy.
- One log reached 283 entries (77 KB) that nothing re-read.

A mechanism comes back only when a second project shows the need.
