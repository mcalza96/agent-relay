# Problems and owning mechanisms

Every mechanism in Agent Relay exists because one of these failures was observed in
practice. Each problem has **exactly one owning mechanism** in the code. A second mechanism
for the same problem is a defect. The README summarizes five of these rows; this is the
complete table.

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
| P9 | Parallel merges break `main` | One merge queue; every merge passes the gate on the fused tree that is pushed, with the full suite or the selection the change can affect | `relay-gate::cola` |
| P10 | N agents exhaust the machine (CPU, disk, quota) | One machine-wide slot budget shared by projects | `relay-gate::ranuras` |
| P11 | The process is tied to one model, harness or language | Harness and gate adapters behind traits; the core is agnostic | `relay-harness`, `relay-gate` adapters |
| P12 | Agents decide what belongs to the human | Roles, signatures on exact SHAs, owner-only windows (`away`) | `relay-request`, `relay-cli::away` |
