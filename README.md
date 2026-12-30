# Agent Relay

**Verified software delivery by agents that do not trust each other.**

**Proof, as of 2026-12-23:** About 1 in 5 gate runs stops a change before it reaches `main` — see [Current results](#current-results).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture/delivery-workflow-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/architecture/delivery-workflow-light.svg">
  <img alt="Delivery flow from ticket to main: ticket, dev, gate, lenses, signature, merge queue, main. Dashed returns via rework mark a red gate run and a supervisor-decided blocking lens finding returning to the dev. The motor records Approved itself for some PRs; the supervisor signs the others." src="docs/architecture/delivery-workflow-light.svg">
</picture>

Agent Relay runs a team of AI agents on one repository — a supervisor, one-shot devs, reviewer lenses and the motor — while a human owner keeps the product and architecture decisions. It is not a prompt library: it is a state machine, a gate and a set of guards that make the work checkable and keep `main` green when several changes land in parallel. It is also not [AgentWorkforce/relay](https://github.com/AgentWorkforce/relay) (consulted 2026-12-23), whose core is messaging between agents on different machines; Agent Relay instead verifies the delivery of one repository into its `main` branch, on one machine.

## A real rejection

This is ticket `ONBOARDING-AGENTE`, in [PR #2442](https://github.com/mcalza96/agent-relay/pull/2442). The first attempt was delivered with the selected tests passing. The gate run on that exact tree returned the change: the tests had passed (68 run, 0 failed), but clippy with `-D warnings` failed on a `needless_borrow` in the Quick start test. The same request was relaunched as a fresh one-shot rework; it removed the borrow, passed review and signature, and was merged on 2026-12-23.

## Problems it solves

Each failure has **exactly one owning mechanism**; a second mechanism for the same problem counts as a defect. Five of the twelve problems are listed below (you can find the full P1–P12 list in [`references/problems.md`](references/problems.md)):

| # | Multi-agent failure | Owning mechanism |
|---|---|---|
| P1 | An agent claims work it did not do, or tests it did not run | Literal evidence + gate on exact tree |
| P2 | An agent makes a test pass by weakening it | Removed-assertion locks (`candados`) and the known-failure ratchet |
| P3 | Agents overwrite each other in a shared checkout | One worktree per request; guard blocks shared-tree mutations |
| P9 | Parallel merges break `main` | One merge queue; the gate runs on the fused tree that is pushed, with either the full suite or the selection the change can affect |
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

The supervisor is not part of the normal path: the motor moves each request forward, and the supervisor signs it and resolves the exceptions. The owner makes the decisions, and the supervisor recommends with evidence. You can find the states and invariants in [`references/model.md`](references/model.md).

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

This route takes you from an empty machine to your first integrated ticket in four steps. You can find the full detail in [`references/readme-detail.md`](references/readme-detail.md#quick-start-detail).

### 1. Requirements

`relay setup --check` names every requirement — macOS (Apple Silicon/Intel), Linux x86_64, Windows on x86_64 (experimental), `git`, a logged-in `gh` and a supported harness (see `adapters/`) — together with the fix for each one, and it never installs any program for you. The installer itself needs `curl`, `tar`, `sha256sum` or `shasum` (on macOS/Linux), or Git for Windows.

### 2. Install `relay`

Install the release package — do not clone the repository first, because a checkout on its own has no `bin/relay` that you could run.

```sh
curl -fsSL https://github.com/mcalza96/agent-relay/releases/latest/download/install.sh | sh
relay --version
```

On Windows (experimental), in PowerShell:

```powershell
irm https://github.com/mcalza96/agent-relay/releases/latest/download/install.ps1 | iex
relay --version
```

You should see `Installed agent-relay (...) at ~/.agents/skills/agent-relay`, followed by `Next step: relay setup`. On macOS and Linux, the installer links `relay` into `~/.local/bin` (extend your `PATH` if it tells you to, and open a new terminal). On Windows (experimental), it creates no link; instead, it adds the skill's `bin` folder to your user `PATH` (open a new terminal). You can find the detail in [`references/readme-detail.md`](references/readme-detail.md#install-relay-package).

### 3. Set up, register the PO and launch one ticket

```sh
cd /path/to/project
relay setup
relay registrar --rol po
```

`relay setup --yes` accepts every default. It finishes ready only when every check row is ready; otherwise, it names each pending row together with its fix and exits with a non-zero status. In interactive mode, it also offers to commit and push the files it has written, and it does so only if you type «sí». If the push fails, the commit stays local and it prints the commands for opening a pull request with `gh pr create`. If you ran the setup inside an agent session, it registered that session as PO; otherwise, run `relay registrar --rol po` (as shown above). A `proyecto.toml` created by setup declares `[revisores]` with two lenses (`inverso`, `comportamiento`) that only advise (`decide` stays `off`): each review spends model quota, and deleting that table turns the reviewers off. You can find the full detail in [`references/readme-detail.md`](references/readme-detail.md#set-up-register-the-po-and-launch-one-ticket).

**Owner alarm channel (optional).** Interactive `relay setup` offers, before it closes, to configure one: Telegram (with a dedicated bot), a command of your own (`relay canal comando -- <program> [args…]`), or nothing — the default. `relay setup --yes` never configures one, and neither does a machine that already has one. `relay setup --check` reports it in the `owner-channel` row: `ready` when it is absent (optional) or healthy, and `warning` when the last send failed. Warning: the alarm text leaves this machine through Telegram or your command, so configure only a channel you trust with it; change or remove it later with `relay canal telegram`, `relay canal comando -- <program> [args…]` or `relay canal quitar`.

The demonstration warns you that it opens a real PR and spends model quota, and it asks for a typed «sí» first. The `--yes --demo` combination asks nothing, while `--yes` on its own never launches the demonstration:

```sh
relay setup --demo
```

It creates the example ticket EXAMPLE-1, enqueues it (with the same function as `relay inbox lanzar`), and shows its advance until it prints the pull request link; if something stops it, it names the motive and exits with a non-zero status. If you re-run it while the demonstration is still open, it follows that same order instead of creating another one. The motor launches a fresh dev session for it in its own worktree; never launch a dev by hand, and never queue the same ticket twice.

### 4. Watch it reach `main`

```sh
relay panel
relay estado
```

`relay panel` gives you a live view, and `relay estado` shows you the board in words. EXAMPLE-1 moves from `pending` to `in progress` to `reported`, and then through the PR, the lenses, the signature and the queue — the motor carries it through all of that, and nobody edits the row by hand. When it is done, it reaches `closed` with its commit on `main`: a ticket has become a commit on `main` without you having to push or merge anything.

## Updating

A package install updates everything together — the program, the skill and the plugins — with a single command, without needing `gh` or any token:

```sh
relay update             # download the latest package, verify its .sha256, swap the folder
relay update --check     # only compare the installed version with the latest release
relay update --rollback  # restore the previous package (kept beside the install), offline
```

After the swap, the project entries are refreshed and the motor is reloaded.

If you installed agent-relay as a git clone, the same `relay update` brings the clone to the latest `main`, builds the program, refreshes the projects and the motor, and ends with a summary of what is left to do by hand. If the clone has uncommitted changes, commits of its own or another branch, it stops before changing anything and shows you the commands that keep your work.

You can find the full detail in [`references/readme-detail.md`](references/readme-detail.md#updating).

## If something fails

Start with the setup check, run inside the project:

```sh
relay setup --check
```

It names the first pending row, together with its fix and with who can do it (`agent` or `human`). Fix that row, re-run `relay setup --check`, and continue. The session gate is one of its rows: if a `relay verificar` rejection is caused by the session, it names `relay registrar --rol <rol>` for you; for any other cause, it sends you back here. You can find the full detail (the plugin entries, a stuck request and the macOS scanners) in [`references/readme-detail.md`](references/readme-detail.md#if-something-fails) and [`references/macos.md`](references/macos.md).

## Current results

Built with itself: the supervisor and the devs run on it. The measurements were taken on 2026-12-23 on `main` at `4e6392a` (the repository dates from 2026-10-01); the gate figures come only from the retained log, covering 2026-12-12 to 2026-12-23.

| Measure | Value | Source |
|---|---|---|
| Pull requests merged | 2,153 | GitHub, 2026-12-23 |
| Commits to `main`, last 30 days | 6,298 | `git rev-list --count --since=2026-11-23 HEAD` |
| Gate runs finished, retained log | 1,575: 893 delivery-stage, 682 merge-stage | `eventos.db`, `gate.finished`, 2026-12-12–23 |
| Delivery-stage runs ended red | 159 of 893 (18%) | same finished runs, `resultado=rojo` |
| Merge-stage runs ended red | 142 of 682 (21%) | same finished runs, `resultado=rojo` |
| Gate time, median / p90 | delivery 3.8 / 9.7 min · merge 4.7 / 9.8 min | same finished runs, `duracion_s` |
| Revert commits in `main`'s history | 3 of 7,334 commits | `git log` subjects starting `Revert "`, at `4e6392a` |

You can read how the numbers that earlier versions left unexplained are now interpreted — merged PRs versus merge commits, and one denominator per rate — in [`references/readme-detail.md`](references/readme-detail.md#how-to-read-two-numbers-that-earlier-versions-left-unexplained).

About a fifth of the gate runs ended red before reaching `main` — they were stopped by a check, not by a reviewer's attention. Every delivery is checked on the exact tree it delivers, and every merge is gated on the fused tree that is pushed, with either the full suite or the selection the change can affect (114 ok-incremental, 12 cache).

## When not to use it

- You work with one agent on one small change: the motor, the gate and the signatures would cost you more than they protect. Gate your branch instead (`no-mistakes`, below).
- You need to coordinate agents across several machines or repositories, or you need persistent workers in a large fleet: that is Gas Town's and AgentWorkforce's problem.
- You want to author the process as code and dispatch it from Slack, a GitHub comment or a web console: that is Archon's approach.
- You have no automated checks: the gate verifies the discipline of the evidence, not the correctness of the code.
- You work outside the supported platforms, or you need a cloud fleet: Windows support is experimental, and the slot budget is per machine, on one machine.

| Tool | What it is | Where it is better than this |
|---|---|---|
| [Gas Town](https://github.com/gastownhall/gastown) | Multi-agent workspace manager over tmux, persistent work state in git-backed hooks, Beads ledger | Fleets across many rigs, persistent polecat identities, oversight agents (Witness, Refinery) detecting stalls and merging at scale |
| [Archon](https://archon.diy/getting-started/why-archon) | YAML workflow DAGs of agent, script, loop and approval nodes, dispatched from terminal, Slack or GitHub | You write the workflow: per-node provider/model choice, custom DAGs, remote dispatch, web console |
| [no-mistakes](https://kunchenguid.github.io/no-mistakes/start-here/introduction) | Local gate in front of `git push`: rebase, AI review, tests, docs and lint in a disposable worktree, then push, PR and CI repair | Gating your own already-committed branch without a team state machine; a hands-off clean PR in one push |

Sources consulted 2026-12-23: [Gas Town repository](https://github.com/gastownhall/gastown), [Archon](https://archon.diy/getting-started/why-archon), [no-mistakes introduction](https://kunchenguid.github.io/no-mistakes/start-here/introduction), [AgentWorkforce/relay](https://github.com/AgentWorkforce/relay).

## Contributing

Contributions are welcome under AGPL-3.0-only: see [`CONTRIBUTING.md`](CONTRIBUTING.md) for the flow and the DCO `Signed-off-by` rule. To report a security problem privately, see [`SECURITY.md`](SECURITY.md) — please do not open a public issue for it.

## Limits, documents and license

The limits are these: one machine per installation (several projects share one motor and a common slot budget — P10 in [`references/problems.md`](references/problems.md)); macOS (Apple Silicon/Intel), Linux x86_64 and Windows x86_64 (experimental); and agents may not edit the project's gate — the Go, Python and Vitest templates are in `templates/gate/`.

The documents are these: [`SKILL.md`](SKILL.md) first, according to your role; the procedures in [`references/`](references/) ([model](references/model.md), [problems](references/problems.md), [README detail](references/readme-detail.md) and the repository map); the contract in [`docs/MAQUINA.md`](docs/MAQUINA.md); and the tickets in [`templates/TICKET.md`](templates/TICKET.md).

License: AGPL-3.0-only. Copyright (C) 2026 Marcelo Calzadilla — `SPDX-License-Identifier: AGPL-3.0-only`. See [`LICENSE`](LICENSE).
