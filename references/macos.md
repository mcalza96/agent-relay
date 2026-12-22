# macOS: keep system scanners out of the build loop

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
means a folder or a binary is still missing. After `relay update` replaces `bin/relay`,
check again: if `syspolicyd` climbs, add the binary once more.
