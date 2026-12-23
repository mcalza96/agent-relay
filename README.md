# Agent Relay

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture/delivery-workflow-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/architecture/delivery-workflow-light.svg">
  <img alt="Delivery flow from ticket to main: ticket, dev, gate, lenses, signature, merge queue and main. The motor records Approved itself for some PRs and the supervisor signs the others. A dashed return through rework back to the dev marks the rework the motor arms after the supervisor reads a blocking lens finding and decides." src="docs/architecture/delivery-workflow-light.svg">
</picture>

**Verified software delivery by agents that do not trust each other.**

Agent Relay runs a software team made of AI agents on one repository - a supervisor,
one-shot devs, reviewer lenses and a motor - with a human owner who keeps product and
architecture decisions. It is not a prompt library: it is a state machine, a gate and a set
of guards that make the agents' work checkable and keep `main` green while many of them
work in parallel.

## The problem

Every mechanism in Agent Relay exists because one of these failures was observed in
practice. Each problem has **exactly one owning mechanism** in the code. A second mechanism
for the same problem is a defect.

| # | Multi-agent failure | Owning mechanism | Crate |
|---|---|---|---|
| P1 | An agent claims work it did not do, or tests it did not run | Literal evidence + the gate runs on the exact delivered tree | `relay-gate` |
| P2 | An agent makes a test pass by weakening it | Removed-assertion locks (`candados`) and the known-failure ratchet | `relay-gate` |
| P3 | Agents overwrite each other in a shared checkout | One worktree per request; the guard blocks shared-tree mutations | `relay-engine::lanzador`, `adapters/*/guard` |
| P4 | A long session drifts: the objective is lost after compaction | Focus anchors re-injected at session start and after compaction | `relay-cli::focus` |
| P5 | A session takes a second task and mixes contexts | One-shot devs: one request, one session, one delivery | `relay-engine::lanzador` |
| P6 | Persistent agents must talk without a human relaying | Mailboxes; a message to an idle agent wakes it | `relay-avisos`, `relay-notify` |
| P7 | Work is dropped: nobody owns a debt once it stalls | Commitments closed only by their outcome, escalating dev → supervisor → owner | `relay-log::compromiso`, `relay-avisos` |
| P8 | The state contradicts itself across files, boards and memories | One event log (`eventos.db`); every view is a projection of it | `relay-log`, `relay-core::transicion` |
| P9 | Parallel merges break `main` | One merge queue; the full suite runs once on the fused tree that is pushed | `relay-gate::cola` |
| P10 | N agents exhaust the machine (CPU, disk, quota) | One machine-wide slot budget shared by projects | `relay-gate::ranuras` |
| P11 | The process is tied to one model, harness or language | Harness and gate adapters behind traits; the core is agnostic | `relay-harness`, `relay-gate` adapters |
| P12 | Agents decide what belongs to the human | Roles, signatures on exact SHAs, owner-only windows (`away`) | `relay-request`, `relay-cli::away` |

## Roles

| Role | Who | Owns |
|---|---|---|
| Owner | The human | Objectives, architecture, acceptance |
| Supervisor | One persistent agent session (the `po` role) | Priorities, tickets, signatures, merge and scope decisions, resolution of escalations |
| Dev | A fresh one-shot session per request | Implementation, tests, one delivery |
| Reviewer lens | A one-shot session per lens and per PR head | The inverse, behavior and core review verdicts |
| Gate | Deterministic checks | The verdict |
| Motor | The `relay` binary state machine | Moving each request: launch, register, review, queue, merge, rework |

The supervisor is not in the normal path: the motor moves the request, and the supervisor
signs and resolves exceptions. The owner decides; the supervisor recommends with evidence.

## The model

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture/request-lifecycle-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/architecture/request-lifecycle-light.svg">
  <img alt="Request lifecycle states from docs/MAQUINA.md: Alta, Encolado, Trabajando, Entregado, EnRevision, PrAbierta, Approved, EnColaMerge, Mergeado and Cerrado, with Detenido, Caido, Devuelto, Escalated and Descartado. Reintentado arms a new attempt in Encolado; round 3 escalates to Escalated, from where the request can be approved or discarded." src="docs/architecture/request-lifecycle-light.svg">
</picture>

```text
command ──asks──▶ transition (relay-core, pure) ──▶ event (relay-log, one writer)
                                                        │
                       views ◀── projections ◀──────────┤
                    (STATUS, mailbox, panel)            ▼
                                              effects (relay-engine motor):
                                              launch, wake, gate, merge, notify
```

- A **request** (`pedido`) is one attempt at one ticket. Its life is the state machine in
  [`docs/MAQUINA.md`](docs/MAQUINA.md): `Alta → Encolado → Trabajando → Entregado →
  EnRevision → PrAbierta → Approved → EnColaMerge → Mergeado → Cerrado`, plus `Detenido`,
  `Caido`, `Devuelto`, `Escalated`, `Descartado`.
- A **commitment** is «this holder owes this outcome» (`ticket:`, `pr:`, `msg:`). It closes on
  the outcome, never on an acknowledgement.
- The **gate** decides; agents never edit the gate that judges them.
- **Rework is a branch**: a red delivery, a blocking lens finding or a merge red arms a new
  one-shot dev with the evidence. The request keeps its id; round 3 escalates instead of
  relaunching.

Reference diagrams: the [architecture SVG](docs/architecture/architecture.svg) and the
request lifecycle above, generated from the
[delivery workflow JSON](docs/architecture/delivery-workflow.json) and
[request lifecycle JSON](docs/architecture/request-lifecycle.json) sources.

## Invariants the code must keep

These are checked in code (architecture tests in the gate), not by review:

1. **One log.** Every state change is an event in `eventos.db`, written only by `relay-log`.
   Paths under `inbox/`, `.sesiones/` and `STATUS.md` are views or caches, regenerable from the log.
2. **One machine.** Every request transition goes through `relay_core::transicion::aplicar`.
   A command that changes a request's state without it is a defect.
3. **Effects follow events.** Launching, waking, gating, merging and notifying are effects the
   motor runs because an event happened — not side paths a command takes on its own.
4. **One mechanism per problem.** The table above is closed: a new mechanism either owns a new
   problem (and gets a row) or replaces the owner (and deletes it in the same change).
5. **One primitive per concern.** Clock, git ancestry, the management root, argument parsing and
   the `relay` invocation each exist once, in the lowest crate that needs them.
6. **Agnostic core.** Model, harness, language and test-runner specifics live in adapters.

## Quick start

```text
For an agent — paste this: install Agent Relay for this operating system.
On macOS/Linux:
curl -fsSL https://github.com/mcalza96/agent-relay/releases/latest/download/install.sh | sh
On Windows (PowerShell):
irm https://github.com/mcalza96/agent-relay/releases/latest/download/install.ps1 | iex
Then, in the target project, run `relay setup --yes` and then
`relay setup --check`. Fix the first pending row it names and re-run
`relay setup --check` until none remain, then run `relay setup --probar`.
Open your agent session in the project and follow
https://github.com/mcalza96/agent-relay#quick-start to register it as PO,
write and launch the example ticket EXAMPLE-1 there, and stop when
EXAMPLE-1 is `closed` with its commit on `main`.
Do not start sessions for the person or install programs without their
permission: when a pending row's actor is `human`, stop and ask for exactly
that step, and never set a gate to `true` to move forward.
```

From an empty machine to your first integrated ticket, in order. Each step shows the
command to run and what you should see.

### 1. Requirements

`relay setup --check` (in step 3, after installing) names every requirement —
macOS or Linux on `x86_64` (Windows on `x86_64` is experimental; see step 2), `git`
in a repository, `gh` installed and logged in, and a supported harness on your
`PATH` (see `adapters/`) — and the fix for each missing one; it never installs
programs for you. Before installing, note that the macOS and Linux installer
uses `curl`, `tar` and `sha256sum` or `shasum`, and on Windows Git for Windows
is required.

### 2. Install `relay`

Install the release package — do not clone first: a checkout on its own has no `bin/relay`
to run.

```sh
curl -fsSL https://github.com/mcalza96/agent-relay/releases/latest/download/install.sh | sh
relay --version
```

On Windows (experimental), in PowerShell:

```powershell
irm https://github.com/mcalza96/agent-relay/releases/latest/download/install.ps1 | iex
relay --version
```

You should see `Installed agent-relay (...) at ~/.agents/skills/agent-relay` and
`Next step: relay setup`. On macOS/Linux the installer links `relay` into `~/.local/bin`; if it prints a
line telling you to extend your `PATH`, add it and open a new terminal before continuing.
On Windows (experimental) it creates no link: it adds the skill's `bin` folder to your user `PATH` instead (open a new terminal to use it there).

### 3. Set up your project

```sh
cd /path/to/project
relay setup
```

`relay setup --yes` takes every default. You should see it end with
`relay setup: ready. Next step: open your agent session ...`. It never commits (it
lists the files to commit — commit those yourself), and running it again changes
nothing.

### 4. Open the PO session and register it

Open your agent session (the harness from step 1) inside the project, and register that
session as the PO (supervisor):

```sh
relay registrar --rol po
```

You should see `registered <session-id> as po (<harness>)`. If `relay setup` already ran
inside an agent session, it registered the PO for you and said so; this step is the one
its `Next step` line prints when it did not.

### 5. Write your first ticket

Create a small example prompt in the management directory, for instance
`<project>-gestion/prompts/EXAMPLE-1.md`:

```text
TO: dev EXAMPLE-1

Implement ticket EXAMPLE-1: add `hello.txt` at the repository root containing
the single line `hello`, run the project's gate over your change, and stop.
```

Any real ticket works the same way: it states the task, the files to read first, what is
forbidden, and where to stop (see `templates/TICKET.md`).

### 6. Launch it

```sh
relay inbox lanzar <project>-gestion/inbox --ticket EXAMPLE-1 --prompt <project>-gestion/prompts/EXAMPLE-1.md --repo /path/to/project
```

You should see the request queued. The motor launches a fresh dev session for it in its
own worktree; never launch a dev by hand, and never queue the same ticket twice.

### 7. Watch it move

```sh
relay panel
relay estado
```

`relay panel` is the live view of sessions, gates and requests; `relay estado` is the
board described in words. The EXAMPLE-1 row moves `pending → in progress → reported`
as the dev works and delivers, then through PR, lens review, signature and the merge
queue — the motor carries it through those states, and nobody edits the row by hand.

### 8. See it integrated

Keep watching with the same two commands from step 7. When the merge finishes, the row
reads `closed` and the dev's commit is on `main`. That is the whole loop: a ticket you
wrote became a commit on `main` without you pushing or merging anything by hand.

## Updating

A package install (the skill folder with `SKILL.md` + `bin/relay`) updates whole —
program, skill and plugins together — with one command, no `gh` and no token:

```sh
relay update             # download the latest package, verify its .sha256, swap the folder
relay update --check     # only compare the installed version with the latest release
relay update --rollback  # restore the previous package (kept beside the install), offline
```

After the swap, every registered project's entries are refreshed and the motor service is
reloaded. If a merge is in course, the update stops before changing anything, and rollback
refuses when a newer `eventos.db` schema is present. A development clone is never updated
this way — keep a clone current with `git pull` instead. Coming from a lone `relay` binary
with no package folder to swap, run the one-line installer from step 2 once to land the
package install, and use `relay update` from then on.

## If something fails

Start with the setup check, in the project:

```sh
relay setup --check
```

It names the first pending row, its fix and who can do it (`agent` or `human`). Fix
that row, re-run `relay setup --check`, and continue from there. The session gate is
one of its rows: when `relay verificar` rejects for a session cause it names
`relay registrar --rol <rol>`; when it rejects for something else, its message sends
you back to `relay setup --check`.

- **The project entries or the Claude plugin look wrong.** Run
  `relay install /path/to/project --check`. You should see `plugin buzon-relay: instalado`,
  or the first problem and the command that fixes it. If Claude Code refuses the
  `agent-relay` marketplace, load the plugin for one session with
  `claude --plugin-dir ~/.agents/skills/agent-relay/adapters/claude/buzon-relay`.

A request that is not advancing shows why in `relay panel` and `relay estado` (the last
state it reached names the blocker). And if a gate run makes the machine crawl on macOS
(`syspolicyd` or `mds_stores` near the top of `top -o cpu`), follow
[`references/macos.md`](references/macos.md): it keeps the system scanners out of the
build loop.

A bare binary on the `PATH` is not enough to run the skill: only the package install
above carries `adapters/`, `SKILL.md` and `references/` beside `bin/relay`. The skill
id is `agent-relay`; `bin/relay` is the only entry point.

## Current results

Agent Relay is built with itself: the supervisor and the devs that work on this repository
run on it. Figures as of 2026-12-15 (the repository started on 2026-10-01).

| Measure | Value | Source |
|---|---|---|
| Pull requests merged | ~1,600 | GitHub |
| Commits to `main`, last 30 days | 5,573 | `git rev-list` |
| Tickets written | 1,333 | management directory |
| Gate runs, last 30 days | 1,294 finished: 784 delivery checks, 510 merge runs | gate queue |
| Gate time, median / p90 | delivery 2.9 / 7.6 min · merge 3.9 / 9.0 min | gate queue |
| Deliveries the gate sent back | 25% (196 of 784), before any PR | gate queue |
| Merges refused on the fused tree | 26% (135 of 512), before `main` | gate queue |
| Python → Rust (started 2026-12-01) | Python 163,820 → 171 lines; Rust 0 → ~225,000 lines in 15 crates, 2,771 tests | `git` |

The refusal rates are the point: a quarter of what agents deliver, and of what would reach
`main`, is stopped by a check instead of by a reviewer's attention.

Cheaper models write all the code, and the project does not decay. Every delivery is
checked on its exact tree, and every merge runs the full suite on the fused tree that
reaches `main`. In the last 30 days the gate sent back 25% of deliveries and refused 26% of
merges, before any of them touched `main`. Across ~3,000 merges to `main`, 2 were reverted.

## Layout

```text
crates/         the system (Rust): core, log, engine, gate, cli and the adapters' cores
adapters/       runtime integration (opencode, claude) - thin, no business logic
docs/           generated contracts (MAQUINA.md) and the architecture diagrams
references/     procedures for agents (evidence, gates, focus, inbox, preview)
templates/      tickets, prompts, epics
SKILL.md        what each role reads first
```
