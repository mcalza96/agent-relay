# Agent Relay

![Agent Relay architecture: command, transition, event log, motor and effects](docs/architecture/architecture.svg)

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

![Request flow: ticket, launch, delivery, PR, lenses, signature, merge queue, main, close](docs/architecture/request-flow.svg)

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

Open the interactive versions: [`architecture.html`](docs/architecture/architecture.html),
[`request-flow.html`](docs/architecture/request-flow.html) and the explainer
[`explainer.html`](docs/architecture/explainer.html).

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

A new install starts from a checkout: clone the repo and run `relay install`:

```sh
git clone https://github.com/mcalza96/agent-relay ~/.agents/skills/agent-relay
~/.agents/skills/agent-relay/bin/relay install /path/to/project
```

`relay install` also installs the `buzon-relay` Claude Code plugin, which wakes an
interactive Claude session when its mailbox gets mail. It writes to the project's
`.claude/settings.local.json`, because the values are paths on this machine, and keeps that
file git-ignored. The first time you open Claude Code in the project, accept the
`agent-relay` marketplace when it asks. To check a machine:

```sh
~/.agents/skills/agent-relay/bin/relay install /path/to/project --check
```

It prints `plugin buzon-relay: instalado`, or the first problem it finds and the command
that fixes it. If your Claude Code refuses the marketplace, load the plugin for one session
with `claude --plugin-dir ~/.agents/skills/agent-relay/adapters/claude/buzon-relay`.

## Upgrading an existing install

A package install (the skill folder with `SKILL.md` + `bin/relay`, no `.git`) updates whole —
program, skill and plugins together — with one command, no `gh` and no token:

```sh
relay update           # download the latest package, verify its .sha256, swap the folder
relay update --check   # only compare the installed version with the latest release
relay update --rollback  # restore the previous package (kept beside the install), offline
```

After the swap, every registered project's entries are refreshed through the same
`relay install` path, and the motor service is reloaded. If a merge is in course, the
update stops before changing anything. Rollback refuses when an `eventos.db` schema newer
than the previous package's schema is present, instead of opening the store with the older
program. A development clone is never updated this way: `skill_al_dia` / `git pull` keeps
those current.

Coming from a v0.2.1 binary-only install (a lone `relay` binary, no package folder to swap):
run the one-line installer once to land the package install — move the old folder aside
first if it sits at `~/.agents/skills/agent-relay` — and from then on `relay update` above
is the path:

```sh
curl -fsSL https://github.com/mcalza96/agent-relay/releases/latest/download/install.sh | sh
```

If your v0.2.1 install is a git clone at that path, keep updating it with `git pull` /
`skill_al_dia` instead; the installer refuses to touch a clone.

Once installed:

```sh
relay verificar                     # the session gate: is this install healthy?
relay estado                        # the board: what each role has in flight
relay lanzar <root>                 # launch the queued devs
relay motor run                    # the motor: deadlines, launches, gates, merges
relay pendientes                   # the pending projection
relay panel                        # the live swarm view
```

The release packages (`relay-macos-universal.tar.gz`, `relay-linux-x86_64.tar.gz`, each
with its `.sha256`) are what `relay dist update` downloads — no `gh`, no token — to
bring an installed package up to date: binary, skill and adapters travel together in
the one package, and the folder is swapped whole. It refuses development clones and
checkouts outright; `skill_al_dia` / `git pull` keeps those current.

```sh
relay dist update
```

A bare binary on the `PATH` is not enough to run the skill: only the package install
above carries `adapters/`, `SKILL.md` and `references/` beside `bin/relay`. The skill
id is `agent-relay`. `bin/relay` is the only entry point.

### macOS: keep system scanners out of the build loop

A swarm compiles and runs tests all day, and every build writes thousands of new files and
fresh executables. Two macOS services react to each of them and can end up using more CPU
than the work itself. Measured on one machine with a gate, six `rustc` and three devs
running: `syspolicyd` went from 163 % CPU to under 2 % after step 1.

1. **Developer Tools permission.** Gatekeeper (`syspolicyd`) checks every new executable a
   build or a test run produces. Open *System Settings → Privacy & Security → Developer
   Tools* and add, with the switch on:
   - your terminal app;
   - the agent harness binary that launches the devs (for opencode, the real binary,
     e.g. `~/.opencode/bin/opencode-real`, not a shell wrapper);
   - `bin/relay` of the installed skill, which runs the motor and the gate.

   In the file picker, press `Cmd+Shift+G` to type a hidden path. The permission is per
   process tree: allowing only the terminal does not cover gates and devs, because the motor
   and the harness start them.

2. **Spotlight.** `mds_stores` indexes every file the builds write. Add these folders under
   *System Settings → Spotlight → Search Privacy* (or *Siri & Spotlight → Spotlight
   Privacy*):
   - the dev worktrees (default `~/.agent-relay/worktrees`);
   - the build caches (`~/.cache/agent-relay`, and `target/` if you build in the project
     checkout);
   - the management folder (`<project>-gestion`).

To check: run `top -o cpu` while a gate runs. `syspolicyd` or `mds_stores` near the top
means a folder or a binary is still missing. After `relay dist update` replaces `bin/relay`,
check again: if `syspolicyd` climbs, add the binary once more.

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
