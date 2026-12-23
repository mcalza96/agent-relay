# Agent Relay

**Verified software delivery by agents that do not trust each other.**

**Proof, as of 2026-12-23:** of the gate runs retained in the event log for 2026-12-12–23, 159 of 893 delivery-stage runs (18%) and 142 of 682 merge-stage runs (21%) ended red before touching `main`, and `main`'s history holds 3 revert commits — see [Current results](#current-results).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture/delivery-workflow-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/architecture/delivery-workflow-light.svg">
  <img alt="Delivery flow from ticket to main: ticket, dev, gate, lenses, signature, merge queue and main. The motor records Approved itself for some PRs and the supervisor signs the others. A dashed return through rework back to the dev marks the rework the motor arms after the supervisor reads a blocking lens finding and decides." src="docs/architecture/delivery-workflow-light.svg">
</picture>

Agent Relay runs a software team of AI agents on one repository — a supervisor, one-shot devs, reviewer lenses and a motor — with a human owner who keeps product and architecture decisions. It is not a prompt library: it is a state machine, a gate and a set of guards that make the agents' work checkable and keep `main` green while many work in parallel. It is not [AgentWorkforce/relay](https://github.com/AgentWorkforce/relay) (consulted 2026-12-23), whose core is letting agents message each other across machines: this project verifies one repository's delivery into `main`, on one machine.

## A real rejection

Ticket `ONBOARDING-AGENTE`, [PR #2442](https://github.com/mcalza96/agent-relay/pull/2442). The dev's first attempt was delivered with its selected tests green. The delivery gate ran on that exact tree and returned it: the tests it ran passed (68 run, 0 failed), but its clippy phase failed with `-D warnings` on a `needless_borrow` in the Quick start test. The worktree was kept, the same request id relaunched as a fresh one-shot rework, and that attempt removed the borrow, passed review and signature, and merged on 2026-12-23. (The supervisor sent the request back once more, for the agent block not standing alone outside the README, before the final merge.)

## Problems it solves

Each failure below has **exactly one owning mechanism** in the code; a second mechanism for the same problem is a defect. Five of the twelve, and the full P1–P12 table in [`references/problems.md`](references/problems.md):

| # | Multi-agent failure | Owning mechanism |
|---|---|---|
| P1 | An agent claims work it did not do, or tests it did not run | Literal evidence + the gate runs on the exact delivered tree |
| P2 | An agent makes a test pass by weakening it | Removed-assertion locks (`candados`) and the known-failure ratchet |
| P3 | Agents overwrite each other in a shared checkout | One worktree per request; the guard blocks shared-tree mutations |
| P9 | Parallel merges break `main` | One merge queue; every merge passes the gate on the fused tree that is pushed, with the full suite or the selection the change can affect |
| P12 | Agents decide what belongs to the human | Roles, signatures on exact SHAs, owner-only windows (`away`) |

## Roles

| Role | Who | Owns |
|---|---|---|
| Owner | The human | Objectives, architecture, acceptance |
| Supervisor | One persistent agent session (the `po` role) | Priorities, tickets, signatures, merge and scope decisions, escalations |
| Dev | A fresh one-shot session per request | Implementation, tests, one delivery |
| Reviewer lens | A one-shot session per lens and per PR head | The inverse, behavior and core review verdicts |
| Gate | Deterministic checks | The verdict |
| Motor | The `relay` binary state machine | Moving each request: launch, register, review, queue, merge, rework |

The supervisor is not in the normal path: the motor moves the request, and the supervisor signs and resolves exceptions. The owner decides; the supervisor recommends with evidence. Request states and invariants: [`references/model.md`](references/model.md).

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
https://github.com/mcalza96/agent-relay#quick-start to register it as PO.
Then ask the person to confirm the demonstration — `relay setup --demo`
opens a real pull request and spends model quota — and only with their
«sí» run `relay setup --demo --yes` there, stopping when it prints the
EXAMPLE-1 pull request link; the motor then carries that PR onward to
`main`, but signing and merging stay with the supervisor and the person.
Do not start sessions for the person or install programs without their
permission: when a pending row's actor is `human`, stop and ask for exactly
that step, and never set a gate to `true` to move forward.
```

From an empty machine to your first integrated ticket, in four steps.

### 1. Requirements

`relay setup --check` (in step 3, after installing) names every requirement — macOS (Apple Silicon or Intel), Linux on x86_64, Windows on x86_64 (experimental), `git` in a repository, `gh` installed and logged in, and a supported harness on your `PATH` (see `adapters/`) — and the fix for each missing one; it never installs programs for you. Before installing, note that the macOS and Linux installer uses `curl`, `tar` and `sha256sum` or `shasum`, and on Windows Git for Windows is required.

### 2. Install `relay`

Install the release package — do not clone first: a checkout on its own has no `bin/relay` to run.

```sh
curl -fsSL https://github.com/mcalza96/agent-relay/releases/latest/download/install.sh | sh
relay --version
```

On Windows (experimental), in PowerShell:

```powershell
irm https://github.com/mcalza96/agent-relay/releases/latest/download/install.ps1 | iex
relay --version
```

You should see `Installed agent-relay (...) at ~/.agents/skills/agent-relay` and `Next step: relay setup`. On macOS/Linux the installer links `relay` into `~/.local/bin`; if it prints a line telling you to extend your `PATH`, add it and open a new terminal before continuing. On Windows (experimental) it creates no link: it adds the skill's `bin` folder to your user `PATH` instead (open a new terminal to use it there).

### 3. Set up, register the PO and launch one ticket

```sh
cd /path/to/project
relay setup
relay registrar --rol po
```

`relay setup --yes` takes every default. It ends with `relay setup: ready. Next step: open your agent session ...` only when every `relay setup --check` row is ready; with any row pending it names each pending row with its fix and exits non-zero instead. In an interactive terminal it lists the files it wrote and, at the end, asks whether to save and upload them to `origin/<current branch>`; only a typed «sí» commits exactly those files and pushes (never forced — a file you had already changed before setup is not included in that commit and is named separately for you to save yourself, and with no current branch (detached `HEAD`) it asks nothing and commits nothing, just listing the files. If the push fails — a protected branch, no permission, no network — it says so with git's reason, the commit stays local and it prints the commands to open a pull request: create a new branch from `HEAD`, push it without forcing, and `gh pr create` against the remote's default branch). With `--yes` or without a terminal it asks nothing and uploads nothing: it lists the files to commit, as before (commit and push those yourself: the config-committed row requires them on the remote's main branch). Running it again changes nothing. A `proyecto.toml` created by setup declares `[revisores]` with two lenses (`inverso`, `comportamiento`) that only advise (`decide` stays `off`): each review spends model quota, and deleting that table turns the reviewers off. If `relay setup` already ran inside an agent session, it registered that session as PO for you; the `registrar` line above is the one its `Next step` prints when it did not.

Now the guided demonstration, in one command. It says first that it will open a real pull request and spend model quota, and asks for a typed «sí» before starting; with `--yes --demo` it asks nothing (`--yes` alone never launches it). Any real ticket works the same way — task, files to read first, what is forbidden, and where to stop (see `templates/TICKET.md`) — but you do not write this one by hand:

```sh
relay setup --demo
```

It creates the example ticket EXAMPLE-1 with its board row, enqueues it with the same function as `relay inbox lanzar`, and shows its advance until it prints the pull request link; if something stops it, it names the motive and exits non-zero (`--json` carries the final state, the motive when it failed, and the link). Re-running it while the demonstration is open follows that same order instead of creating another. The motor launches a fresh dev session for it in its own worktree; never launch a dev by hand, and never queue the same ticket twice.

### 4. Watch it reach `main`

```sh
relay panel
relay estado
```

`relay panel` is the live view of sessions, gates and requests; `relay estado` is the board in words. The EXAMPLE-1 row moves `pending → in progress → reported`, then through PR, lens review, signature and the merge queue — the motor carries it, and nobody edits the row by hand. When the merge finishes, the row reads `closed` with its commit on `main`: a ticket you wrote became a commit on `main` without you pushing or merging anything by hand.

## Updating

A package install (the skill folder with `SKILL.md` + `bin/relay`) updates whole — program, skill and plugins together — with one command, no `gh` and no token:

```sh
relay update             # download the latest package, verify its .sha256, swap the folder
relay update --check     # only compare the installed version with the latest release
relay update --rollback  # restore the previous package (kept beside the install), offline
```

After the swap, every registered project's entries are refreshed and the motor service is reloaded. If a merge is in course, the update stops before changing anything, and rollback refuses when a newer `eventos.db` schema is present. A development clone is never updated this way — keep a clone current with `git pull` instead. Coming from a lone `relay` binary with no package folder to swap, run the one-line installer from step 2 once to land the package install, and use `relay update` from then on.

## If something fails

Start with the setup check, in the project:

```sh
relay setup --check
```

It names the first pending row, its fix and who can do it (`agent` or `human`). Fix that row, re-run `relay setup --check`, and continue from there. The session gate is one of its rows: when `relay verificar` rejects for a session cause it names `relay registrar --rol <rol>`; when it rejects for something else, its message sends you back to `relay setup --check`.

- **The project entries or the Claude plugin look wrong.** Run `relay install /path/to/project --check`. You should see `plugin buzon-relay: instalado`, or the first problem and the command that fixes it. If Claude Code refuses the `agent-relay` marketplace, load the plugin for one session with `claude --plugin-dir ~/.agents/skills/agent-relay/adapters/claude/buzon-relay`.

A request that is not advancing shows why in `relay panel` and `relay estado` (the last state it reached names the blocker). And if a gate run makes the machine crawl on macOS (`syspolicyd` or `mds_stores` near the top of `top -o cpu`), follow [`references/macos.md`](references/macos.md): it keeps the system scanners out of the build loop. A bare binary on the `PATH` is not enough to run the skill: only the package install above carries `adapters/`, `SKILL.md` and `references/` beside `bin/relay`. The skill id is `agent-relay`; `bin/relay` is the only entry point.

## Current results

Agent Relay is built with itself: the supervisor and the devs that work on this repository run on it. Figures measured on 2026-12-23 over `main` at `4e6392a` (the repository started on 2026-10-01); the gate figures cover only the runs the event log still retains, 2026-12-12–23.

| Measure | Value | Source |
|---|---|---|
| Pull requests merged | 2,153 | GitHub, 2026-12-23 |
| Commits to `main`, last 30 days | 6,298 | `git rev-list --count --since=2026-11-23 HEAD` |
| Gate runs finished, retained log | 1,575: 893 delivery-stage, 682 merge-stage | `eventos.db`, `gate.finished`, 2026-12-12–23 |
| Delivery-stage runs ended red | 159 of 893 (18%) | same finished runs, `resultado=rojo` |
| Merge-stage runs ended red | 142 of 682 (21%) | same finished runs, `resultado=rojo` |
| Gate time, median / p90 | delivery 3.8 / 9.7 min · merge 4.7 / 9.8 min | same finished runs, `duracion_s` |
| Revert commits in `main`'s history | 3 of 7,334 commits | `git log` subjects starting `Revert "`, at `4e6392a` |

How to read two numbers that earlier versions left unexplained:

- **Merged PRs are not merge commits.** `main` holds 3,602 merge commits, but only 1,653 are `Merge pull request #…` commits; the other 1,949 merge dev branches into each other (syncing a branch with `main`, merging a topic branch into a working line) and entered the history when the working line merged. Squash merges add merged PRs with no merge commit at all, which is why 2,153 merged PRs exceed 1,653 PR merge commits.
- **Rates now share one denominator.** The previous snapshot quoted 510 finished merge runs next to a 512 denominator from a different cohort, with no surviving definition of the difference. The rates above divide red runs by the finished runs of the same stage in the same retained window, so numerator and denominator always match.

The refusal rates are the point: about a fifth of the gate runs ended red before touching `main`, stopped by a check instead of by a reviewer's attention. Every delivery is checked on its exact tree. Every merge passes the gate on the fused tree that reaches `main`; the gate runs the full suite or the selection the change can affect — in the retained log, 114 merges ended ok-incremental (only the tests the change can affect) and 12 ended cache.

## When not to use it

- One agent on one small change: the motor, gate and signatures cost more than they protect. Gate the branch instead (`no-mistakes`, below).
- Agents must coordinate across machines or repositories, or keep persistent worker identities in a large fleet: Gas Town's or AgentWorkforce's problem.
- You need to author the process as code and dispatch it from Slack, a GitHub comment or a web console: Archon's.
- The project has no automated checks to give the gate: without a runnable suite the gate can verify evidence discipline, but not correctness.
- You are outside the supported platforms — macOS (Apple Silicon or Intel), Linux on x86_64, Windows on x86_64 (experimental) — or you need a cloud fleet: Windows support here is experimental, and the slot budget is machine-wide, on one machine.

| Tool | What it is | Where it is better than this |
|---|---|---|
| [Gas Town](https://gastown.dev/docs/overview) | Multi-agent workspace manager over tmux, persistent work state in git-backed hooks, Beads ledger | Fleets across many rigs, persistent polecat identities, oversight agents (Witness, Refinery) detecting stalls and merging at scale |
| [Archon](https://archon.diy/getting-started/why-archon) | YAML workflow DAGs of agent, script, loop and approval nodes, dispatched from terminal, Slack or GitHub | You write the workflow: per-node provider/model choice, custom DAGs, remote dispatch, web console |
| [no-mistakes](https://kunchenguid.github.io/no-mistakes/start-here/introduction) | Local gate in front of `git push`: rebase, AI review, tests, docs and lint in a disposable worktree, then push, PR and CI repair | Gating your own already-committed branch without a team state machine; a hands-off clean PR in one push |

Sources consulted 2026-12-23: [Gas Town overview](https://gastown.dev/docs/overview), [Archon](https://archon.diy/getting-started/why-archon), [no-mistakes introduction](https://kunchenguid.github.io/no-mistakes/start-here/introduction), [AgentWorkforce/relay](https://github.com/AgentWorkforce/relay).

## Limits, documents and license

Limits: one machine per installation — one installation serves several projects on the same machine, with one motor and a common slot budget (the machine-wide slot budget is P10 in [`references/problems.md`](references/problems.md)); macOS (Apple Silicon or Intel), Linux on x86_64, Windows on x86_64 (experimental); a project gate the agents may not edit — gate templates for Go, Python and Vitest are in `templates/gate/`.

Documents: [`SKILL.md`](SKILL.md) is what each role reads first; procedures for agents live in [`references/`](references/) (evidence, gates, focus, inbox, preview, and the [model](references/model.md) and [problems](references/problems.md) tables); the contract is [`docs/MAQUINA.md`](docs/MAQUINA.md); tickets start from [`templates/TICKET.md`](templates/TICKET.md).

```text
crates/         the system (Rust): core, log, engine, gate, cli and the adapters' cores
adapters/       runtime integration (opencode, claude) - thin, no business logic
docs/           generated contracts (MAQUINA.md) and the architecture diagrams
references/     procedures for agents (evidence, gates, focus, inbox, preview)
templates/      tickets, prompts, epics
SKILL.md        what each role reads first
```

License: AGPL-3.0-only — see [`LICENSE`](LICENSE).
