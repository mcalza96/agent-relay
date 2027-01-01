# The model and the invariants

Detail behind the README summary: the request lifecycle, the commitment and gate
definitions, and the invariants the code must keep.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../docs/architecture/request-lifecycle-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="../docs/architecture/request-lifecycle-light.svg">
  <img alt="Request lifecycle states from docs/MAQUINA.md: Alta, Encolado, Trabajando, Entregado, EnRevision, PrAbierta, Approved, EnColaMerge, Mergeado and Cerrado, with Detenido, Caido, Devuelto, Escalated and Descartado. Reintentado arms a new attempt in Encolado; round 3 escalates to Escalated, from where the request can be approved or discarded." src="../docs/architecture/request-lifecycle-light.svg">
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
  [`docs/MAQUINA.md`](../docs/MAQUINA.md): `Alta → Encolado → Trabajando → Entregado →
  EnRevision → PrAbierta → Approved → EnColaMerge → Mergeado → Cerrado`, plus `Detenido`,
  `Caido`, `Devuelto`, `Escalated`, `Descartado`.
- A **commitment** is «this holder owes this outcome» (`ticket:`, `pr:`, `msg:`). It closes on
  the outcome, never on an acknowledgement.
- The **gate** decides; agents never edit the gate that judges them.
- **Rework is a branch**: a red delivery, a blocking lens finding or a merge red arms a new
  one-shot dev with the evidence. The request keeps its id; round 3 escalates instead of
  relaunching.
- **A repeat review converges**: the lens gets the ticket, its own previous blocking findings and
  the changes since. An older defect found late blocks only by its harm; the rest stay as notes.

Reference diagrams: the [architecture SVG](../docs/architecture/architecture.svg) and the
request lifecycle above, generated from the
[delivery workflow JSON](../docs/architecture/delivery-workflow.json) and
[request lifecycle JSON](../docs/architecture/request-lifecycle.json) sources.

## Invariants the code must keep

These are checked in code (architecture tests in the gate), not by review:

1. **One log.** Every state change is an event in `eventos.db`, written only by `relay-log`.
   Paths under `inbox/`, `.sesiones/` and `STATUS.md` are views or caches, regenerable from the log.
2. **One machine.** Every request transition goes through `relay_core::transicion::aplicar`.
   A command that changes a request's state without it is a defect.
3. **Effects follow events.** Launching, waking, gating, merging and notifying are effects the
   motor runs because an event happened — not side paths a command takes on its own.
4. **One mechanism per problem.** The problems table is closed: a new mechanism either owns a new
   problem (and gets a row) or replaces the owner (and deletes it in the same change).
5. **One primitive per concern.** Clock, git ancestry, the management root, argument parsing and
   the `relay` invocation each exist once, in the lowest crate that needs them.
6. **Agnostic core.** Model, harness, language and test-runner specifics live in adapters.
