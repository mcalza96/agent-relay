# README detail

Detail moved out of [`README.md`](../README.md) so the front page stays short.
Nothing here is lost: the README keeps the commands and links to these sections.

## Quick start detail

### Install (`relay` package)

You should see `Installed agent-relay (...) at ~/.agents/skills/agent-relay` and `Next step: relay setup`. On macOS/Linux the installer links `relay` into `~/.local/bin`; if it prints a line telling you to extend your `PATH`, add it and open a new terminal before continuing. On Windows (experimental) it creates no link: it adds the skill's `bin` folder to your user `PATH` instead (open a new terminal to use it there).

### Set up, register the PO and launch one ticket

`relay setup --yes` takes every default. It ends with `relay setup: ready. Next step: open your agent session ...` only when every `relay setup --check` row is ready; with any row pending it names each pending row with its fix and exits non-zero instead. In an interactive terminal it lists the files it wrote and, at the end, asks whether to save and upload them to `origin/<current branch>`; only a typed «sí» commits exactly those files and pushes (never forced — a file you had already changed before setup is not included in that commit and is named separately for you to save yourself, and with no current branch (detached `HEAD`) it asks nothing and commits nothing, just listing the files. If the push fails — a protected branch, no permission, no network — it says so with git's reason, the commit stays local and it prints the commands to open a pull request: create a new branch from `HEAD`, push it without forcing, and `gh pr create` against the remote's default branch). With `--yes` or without a terminal it asks nothing and uploads nothing: it lists the files to commit, as before (commit and push those yourself: the config-committed row requires them on the remote's main branch). Running it again changes nothing. If `relay setup` already ran inside an agent session, it registered that session as PO for you; the `registrar` line above is the one its `Next step` prints when it did not.

Now the guided demonstration, in one command. It says first that it will open a real pull request and spend model quota, and asks for a typed «sí» before starting; with `--yes --demo` it asks nothing (`--yes` alone never launches it). Any real ticket works the same way — task, files to read first, what is forbidden, and where to stop (see [`templates/TICKET.md`](../templates/TICKET.md)) — but you do not write this one by hand:

It creates the example ticket EXAMPLE-1 with its board row, enqueues it with the same function as `relay inbox lanzar`, and shows its advance until it prints the pull request link; if something stops it, it names the motive and exits non-zero (`--json` carries the final state, the motive when it failed, and the link). Re-running it while the demonstration is open follows that same order instead of creating another. The motor launches a fresh dev session for it in its own worktree; never launch a dev by hand, and never queue the same ticket twice.

### Watch it reach `main`

`relay panel` is the live view of sessions, gates and requests; `relay estado` is the board in words. The EXAMPLE-1 row moves `pending → in progress → reported`, then through PR, lens review, signature and the merge queue — the motor carries it, and nobody edits the row by hand. When the merge finishes, the row reads `closed` with its commit on `main`: a ticket you wrote became a commit on `main` without you pushing or merging anything by hand.

## A real rejection, detail

The supervisor sent the request back once more, for the agent block not standing alone outside the README, before the final merge.

## Updating

A package install (the skill folder with `SKILL.md` + `bin/relay`) updates whole — program, skill and plugins together — with one command, no `gh` and no token:

After the swap, every registered project's entries are refreshed, its generated files (`.agent-relay/`) are brought to the new version's templates and the motor service is reloaded. The summary lists the files left to commit in each project; relay never commits them for you. If a merge is in course, the update stops before changing anything, and rollback refuses when a newer `eventos.db` schema is present. Coming from a lone `relay` binary with no package folder to swap, run the one-line installer from step 2 once to land the package install, and use `relay update` from then on.

A git clone of agent-relay used as the installed skill updates with the same command, run through its own `bin/relay`. It takes the latest `main`, not the latest release:

1. It fetches and fast-forwards the clone, compiles, signs on macOS and swaps `bin/relay`. `git pull` alone moves the sources and leaves the old program running; run `relay update` after it and only the build is redone.
2. It updates the installed copies of the Claude plugin, refreshes every registered project and restarts the motor. If a merge started during the build, the motor is left alone and the summary says so.
3. It prints a summary: version and commit, projects, plugin, motor, and what is left by hand. A step that failed appears as `PENDING` with its command, and the exit code is 1.

It stops before changing anything when the clone has uncommitted changes, commits of its own or another branch, and prints the commands that keep that work. If the build fails, the clone goes back and the previous program stays. `relay update --check` compares the commit of the program with `main` and changes nothing; `--rollback` is only for package installs. A clone at 0.5.3 or older does not know this yet: run `relay skill_al_dia <inbox> --forzar` once and use `relay update` from then on. On Windows a clone is not updated in place: use the package install.

## If something fails

- **The project entries or the Claude plugin look wrong.** Run `relay install /path/to/project --check`. You should see `plugin buzon-relay: instalado`, or the first problem and the command that fixes it. If Claude Code refuses the `agent-relay` marketplace, load the plugin for one session with `claude --plugin-dir ~/.agents/skills/agent-relay/adapters/claude/buzon-relay`.

A request that is not advancing shows why in `relay panel` and `relay estado` (the last state it reached names the blocker). And if a gate run makes the machine crawl on macOS (`syspolicyd` or `mds_stores` near the top of `top -o cpu`), follow [`references/macos.md`](macos.md): it keeps the system scanners out of the build loop. A bare binary on the `PATH` is not enough to run the skill: only the package install above carries `adapters/`, `SKILL.md` and `references/` beside `bin/relay`. The skill id is `agent-relay`; `bin/relay` is the only entry point.

## How to read two numbers that earlier versions left unexplained

- **Merged PRs are not merge commits.** `main` holds 3,602 merge commits, but only 1,653 are `Merge pull request #…` commits; the other 1,949 merge dev branches into each other (syncing a branch with `main`, merging a topic branch into a working line) and entered the history when the working line merged. Squash merges add merged PRs with no merge commit at all, which is why 2,153 merged PRs exceed 1,653 PR merge commits.
- **Rates now share one denominator.** The previous snapshot quoted 510 finished merge runs next to a 512 denominator from a different cohort, with no surviving definition of the difference. The rates above divide red runs by the finished runs of the same stage in the same retained window, so numerator and denominator always match.

## Repository map

```text
crates/         the system (Rust): core, log, engine, gate, cli and the adapters' cores
adapters/       runtime integration (opencode, claude) - thin, no business logic
docs/           generated contracts (MAQUINA.md) and the architecture diagrams
references/     procedures for agents (evidence, gates, focus, inbox, preview)
templates/      tickets, prompts, epics
SKILL.md        what each role reads first
```
