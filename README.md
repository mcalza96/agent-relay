# Agent Relay

**Verified software delivery by agents that do not trust each other.**

**Proof, as of 2026-12-23:** About 1 in 5 gate runs stops a change before it reaches `main` — see [Current results](#current-results).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture/delivery-workflow-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/architecture/delivery-workflow-light.svg">
  <img alt="Delivery flow from ticket to main: ticket, dev, gate, lenses, signature, merge queue, main. Dashed returns via rework mark a red gate run and a supervisor-decided blocking lens finding returning to the dev. The motor records Approved itself for some PRs; the supervisor signs the others." src="docs/architecture/delivery-workflow-light.svg">
</picture>

Agent Relay runs a team of AI agents on one repository — supervisor, one-shot devs, reviewer lenses, motor — with a human owner keeping product/architecture decisions. Not a prompt library: a state machine, gate and guards that make work checkable and keep `main` green in parallel. Not [AgentWorkforce/relay](https://github.com/AgentWorkforce/relay) (consulted 2026-12-23), whose core is cross-machine agent messaging; this verifies one repository's delivery into `main`, on one machine.

## A real rejection

Ticket `ONBOARDING-AGENTE`, [PR #2442](https://github.com/mcalza96/agent-relay/pull/2442). First attempt delivered with selected tests green. Gate on that exact tree returned it: tests passed (68 run, 0 failed), clippy `-D warnings` failed on a `needless_borrow` in the Quick start test. Same request id relaunched as a fresh one-shot rework; it removed the borrow, passed review/signature, merged 2026-12-23.

## Problems it solves

Each failure has **exactly one owning mechanism**; a second for the same problem is a defect. Five of twelve (full P1–P12 in [`references/problems.md`](references/problems.md)):

| # | Multi-agent failure | Owning mechanism |
|---|---|---|
| P1 | An agent claims work it did not do, or tests it did not run | Literal evidence + gate on exact tree |
| P2 | An agent makes a test pass by weakening it | Removed-assertion locks (`candados`) and the known-failure ratchet |
| P3 | Agents overwrite each other in a shared checkout | One worktree per request; guard blocks shared-tree mutations |
| P9 | Parallel merges break `main` | One merge queue; gate on the fused tree pushed — full suite or selection the change can affect |
| P12 | Agents decide what belongs to the human | Roles, signatures on exact SHAs, owner-only windows (`away`) |

## Roles

| Role | Who | Owns |
|---|---|---|
| Owner | The human | Objectives, architecture, acceptance |
| Supervisor | One persistent agent session (the `po` role) | Priorities, tickets, signatures, merges/scope, escalations |
| Dev | A fresh one-shot session per request | Implementation, tests, one delivery |
| Reviewer lens | A one-shot session per lens and per PR head | Inverse, behavior and core verdicts |
| Gate | Deterministic checks | The verdict |
| Motor | The `relay` binary state machine | Launch, register, review, queue, merge, rework |

Supervisor is not in normal path: motor moves request; supervisor signs and resolves exceptions. Owner decides; supervisor recommends with evidence. States/invariants: [`references/model.md`](references/model.md).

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

From an empty machine to your first integrated ticket, in four steps. Full detail: [`references/readme-detail.md`](references/readme-detail.md#quick-start-detail).

### 1. Requirements

`relay setup --check` names every requirement — macOS (Apple Silicon/Intel), Linux x86_64, Windows on x86_64 (experimental), `git`, logged-in `gh`, supported harness (see `adapters/`) — with each fix; it never installs programs. Installer needs `curl`, `tar`, `sha256sum` or `shasum` (macOS/Linux) or Git for Windows.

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

Expect `Installed agent-relay (...) at ~/.agents/skills/agent-relay` and `Next step: relay setup`. macOS/Linux: links `relay` into `~/.local/bin` (extend `PATH` if told, new terminal). Windows (experimental): no link — it adds the skill's `bin` folder to your user `PATH` instead (new terminal). Detail: [`references/readme-detail.md`](references/readme-detail.md#install-relay-package).

### 3. Set up, register the PO and launch one ticket

```sh
cd /path/to/project
relay setup
relay registrar --rol po
```

`relay setup --yes` takes every default; ends ready only when every check row is ready, else names each pending row + fix, exits non-zero. Interactively: lists files written, asks to save/upload to `origin/<current branch>`; only typed «sí» commits exactly those files and pushes — never forced, previously-changed files excluded and named, detached `HEAD` commits nothing. Push failure: git's reason shown, commit stays local, new-branch + `gh pr create` commands printed. `--yes`/no terminal: asks/uploads nothing, lists files. Re-running changes nothing. Setup in an agent session registered it as PO; otherwise `relay registrar --rol po` (above). Full detail: [`references/readme-detail.md`](references/readme-detail.md#set-up-register-the-po-and-launch-one-ticket).

The demo warns it opens a real PR and spends quota, asks typed «sí» first (`--yes --demo` asks nothing; `--yes` alone never launches it):

```sh
relay setup --demo
```

It creates EXAMPLE-1, enqueues it (same function as `relay inbox lanzar`), shows advance to the pull request link; stopped: motive named, non-zero exit. Re-running while open follows same order. Motor launches fresh dev in own worktree — never by hand, never queue same ticket twice.

### 4. Watch it reach `main`

```sh
relay panel
relay estado
```

`relay panel` live view; `relay estado` board in words. EXAMPLE-1 moves `pending → in progress → reported`, then PR/lenses/signature/queue — motor carries it, nobody edits row. Done: `closed` with its commit on `main` — a ticket became a commit on `main` without you pushing/merging.

## Updating

A package install updates whole — program, skill and plugins together — with one command, no `gh` and no token:

```sh
relay update             # download the latest package, verify its .sha256, swap the folder
relay update --check     # only compare the installed version with the latest release
relay update --rollback  # restore the previous package (kept beside the install), offline
```

After the swap, project entries refresh and the motor reloads. Full detail: [`references/readme-detail.md`](references/readme-detail.md#updating).

## If something fails

Start with the setup check, in the project:

```sh
relay setup --check
```

It names the first pending row, its fix and who can do it (`agent` or `human`). Fix that row, re-run `relay setup --check`, and continue. The session gate is one of its rows: a `relay verificar` rejection for a session cause names `relay registrar --rol <rol>`; any other cause sends you back here. Full detail (plugin entries, a stuck request, macOS scanners): [`references/readme-detail.md`](references/readme-detail.md#if-something-fails) and [`references/macos.md`](references/macos.md).

## Current results

Built with itself: supervisor and devs run on it. Measured 2026-12-23 on `main` at `4e6392a` (repo since 2026-10-01); gate figures: retained log only, 2026-12-12–23.

| Measure | Value | Source |
|---|---|---|
| Pull requests merged | 2,153 | GitHub, 2026-12-23 |
| Commits to `main`, last 30 days | 6,298 | `git rev-list --count --since=2026-11-23 HEAD` |
| Gate runs finished, retained log | 1,575: 893 delivery-stage, 682 merge-stage | `eventos.db`, `gate.finished`, 2026-12-12–23 |
| Delivery-stage runs ended red | 159 of 893 (18%) | same finished runs, `resultado=rojo` |
| Merge-stage runs ended red | 142 of 682 (21%) | same finished runs, `resultado=rojo` |
| Gate time, median / p90 | delivery 3.8 / 9.7 min · merge 4.7 / 9.8 min | same finished runs, `duracion_s` |
| Revert commits in `main`'s history | 3 of 7,334 commits | `git log` subjects starting `Revert "`, at `4e6392a` |

How earlier versions' unexplained numbers are now read — merged PRs vs merge commits, and one denominator per rate: [`references/readme-detail.md`](references/readme-detail.md#how-to-read-two-numbers-that-earlier-versions-left-unexplained).

About a fifth of gate runs ended red before `main` — stopped by a check, not reviewer's attention. Every delivery checked on exact tree; every merge gated on fused tree pushed — full suite or affected selection (114 ok-incremental, 12 cache).

## When not to use it

- One agent on one small change: the motor, gate and signatures cost more than they protect. Gate the branch instead (`no-mistakes`, below).
- Coordinate across machines/repos, or persistent workers in a large fleet: Gas Town's/AgentWorkforce's problem.
- Author process as code, dispatch from Slack/GitHub comment/web console: Archon's.
- No automated checks: gate verifies evidence discipline, not correctness.
- Outside supported platforms, or need cloud fleet: Windows experimental; slot budget machine-wide, one machine.

| Tool | What it is | Where it is better than this |
|---|---|---|
| [Gas Town](https://github.com/gastownhall/gastown) | Multi-agent workspace manager over tmux, persistent work state in git-backed hooks, Beads ledger | Fleets across many rigs, persistent polecat identities, oversight agents (Witness, Refinery) detecting stalls and merging at scale |
| [Archon](https://archon.diy/getting-started/why-archon) | YAML workflow DAGs of agent, script, loop and approval nodes, dispatched from terminal, Slack or GitHub | You write the workflow: per-node provider/model choice, custom DAGs, remote dispatch, web console |
| [no-mistakes](https://kunchenguid.github.io/no-mistakes/start-here/introduction) | Local gate in front of `git push`: rebase, AI review, tests, docs and lint in a disposable worktree, then push, PR and CI repair | Gating your own already-committed branch without a team state machine; a hands-off clean PR in one push |

Sources consulted 2026-12-23: [Gas Town repository](https://github.com/gastownhall/gastown), [Archon](https://archon.diy/getting-started/why-archon), [no-mistakes introduction](https://kunchenguid.github.io/no-mistakes/start-here/introduction), [AgentWorkforce/relay](https://github.com/AgentWorkforce/relay).

## Contributing

Contributions are welcome under AGPL-3.0-only: see [`CONTRIBUTING.md`](CONTRIBUTING.md) for the flow and the DCO `Signed-off-by` rule. To report a security problem privately, see [`SECURITY.md`](SECURITY.md) — please do not open a public issue for it.

## Limits, documents and license

Limits: one machine per installation (several projects, one motor, common slot budget — P10 in [`references/problems.md`](references/problems.md)); macOS (Apple Silicon/Intel), Linux x86_64, Windows x86_64 (experimental); agents may not edit project gate — Go/Python/Vitest templates in `templates/gate/`.

Documents: [`SKILL.md`](SKILL.md) first per role; procedures in [`references/`](references/) ([model](references/model.md), [problems](references/problems.md), [README detail](references/readme-detail.md) + repository map); contract [`docs/MAQUINA.md`](docs/MAQUINA.md); tickets [`templates/TICKET.md`](templates/TICKET.md).

License: AGPL-3.0-only. Copyright (C) 2026 Marcelo Calzadilla — `SPDX-License-Identifier: AGPL-3.0-only`. See [`LICENSE`](LICENSE).
