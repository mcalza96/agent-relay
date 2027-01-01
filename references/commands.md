# Comandos de `relay`

> Generado por `relay generar` desde la definición de comandos del CLI. No editar a mano: el nombre, la línea de uso y el grupo de cada comando se declaran juntos en `crates/relay-dist/src/comandos.rs`, la misma tabla que construye `relay --help`.

## Uso diario

- `relay resolve` — supervisor exit from an escalated order (native): <inbox> <pedido> approve | return "<motivo>" | discard "<motivo>"
- `relay inbox` — buzones (native): send|leer|ack|check
- `relay panel` — panel: live global view (native)
- `relay medir` — mailbox and post-merge red metrics (native): buzon|rojos-post-merge <gestion> [...]
- `relay rendimiento` — read-only snapshot of time and resource use (native): <gestion> [--dias N] [--desde FECHA] [--json]
- `relay presupuesto` — tokens per dev intento and per mailbox per day (read-only): <gestion> [--dias N] [--json]
- `relay metricas` — honest metrics of a management (native): <gestion> [--dias N] [--json]
- `relay check_report` — report evidence blocks (native): <report> [--run] [--only N...] [--mask REGEX...]
- `relay dist` — distribution (native): build|update|install
- `relay db` — read-only event database (native): pedido|ticket|pr|pendientes|esquema
- `relay wake` — manual wake (native): <inbox> <buzon> | --pm
- `relay skill_al_dia` — installed skill freshness (native): <buzon> [--forzar]
- `relay away` — away mode (native)
- `relay maqueta` — maqueta aprobar (native): aprobar <gestion> <archivo>
- `relay build` — dist alias (native)
- `relay config` — project config (native): show|env-cache|cache-arbol
- `relay dev_worktree` — native actions plus the native help
- `relay estado` — board readout (native): [INBOX|GESTION|PROYECTO] [--rol R] [--json]
- `relay focus` — focus (native)
- `relay install` — dist alias (native): [PROJECT]
- `relay status` — board (native)
- `relay trinquete` — ratchet (native)
- `relay update` — dist alias (native)
- `relay generar` — generated tree (native): [proyecto]
- `relay quien` — session mailbox (native): [cwd] [--sesion SID]
- `relay init` — create a management directory (native, idempotent, registers the pair): <gestion> [--repo DIR]
- `relay setup` — guided project setup (native): [project] [--yes] [--gate CMD] [--harness H] [--modelo M] [--gestion DIR] [--check] [--probar] [--demo] [--json]
- `relay registrar` — register this session (native): --rol <rol> [--harness H] [--sesion ID]
- `relay canal` — alarm channel to your phone or a command (native): telegram | comando -- <program> [args…] | probar | estado | quitar

## Internos

Los comandos internos los corre el motor, un hook o el lanzador: nadie los corre a mano. Si una tarea te pide uno, el planteo está mal: escálalo al supervisor en vez de correrlo.

- `relay log` — event log (native): import [--seco]
- `relay request` — request state (native): transition | show | reparar-mergeada
- `relay turn-end` — Stop hook (native): keep a turn that closes on a promise or with a live mandate and nothing running
- `relay mapa-compactacion` — post-compaction code map (native, MAPA-COMPACTACION): <inbox> --sesion <sid> --worktree <dir>
- `relay compromiso` — open commitments (native): mios <inbox> --buzon B
- `relay mandate` — mandates (native): open|close|show --inbox DIR
- `relay recursos` — request resources (native): barrer [--dry-run] [--json]
- `relay avisos` — notices from transitions (native): pasar
- `relay motor` — deadline daemon (native): [run] tick | instalar [--retirar-fondo] [--seco]
- `relay ancla` — session anchor (native): [<proyecto>]
- `relay maquina` — machine contract (native): render docs/MAQUINA.md from the table
- `relay lanzables` — launchables (native): --json [--gestion DIR]
- `relay sesiones` — session registry (native): show <inbox> [--json]
- `relay borde` — inactivity edge and agent state report (native): <inbox> --sesion <sid> --estado idle|working|waiting [--pid <pid>] [--fallo <error>]
- `relay despertar` — wake core (native)
- `relay despliegue` — deploy (native)
- `relay gate` — native gate: tests-avisar
- `relay gate_cola` — merge queue (native): paso|ejecutar
- `relay lanzar` — launcher (native)
- `relay lectura` — bounded-read verdict (native): decidir
- `relay tests` — dev test-run summary (native): resumen --log FILE --worktree DIR --comando CMD
- `relay mapa` — exploration map query + read streak (native): consulta|racha
- `relay pendientes` — pending projection (native)
- `relay scan` — bounded-scan verdict (native): decidir
- `relay verificar` — session gate (native): [proyecto]
