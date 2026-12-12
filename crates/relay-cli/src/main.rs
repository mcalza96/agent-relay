//! `relay` binary (RUST-94): all Python is gone, no router remains.
//!
//! `relay --help` lists the native commands; an unknown subcommand answers
//! the native help error (clap) and never delegates to Python.
//!
//! RUST-IDIOMA (RUST-44): the native surface is English only. The legacy
//! Spanish aliases were removed; every caller uses the English names.
#![forbid(unsafe_code)]
use clap::{Arg, ArgAction, Command};

#[path = "cmd/alarma.rs"]
mod alarma;
#[path = "cmd/ancla.rs"]
mod ancla;
#[path = "cmd/archivar.rs"]
mod archivar;
#[path = "cmd/archivar_cola.rs"]
mod archivar_cola;
#[path = "cmd/archivar_piernas.rs"]
mod archivar_piernas;
#[path = "cmd/archivar_tableros.rs"]
mod archivar_tableros;
#[path = "cmd/args.rs"]
mod args;
#[path = "cmd/avisos.rs"]
mod avisos;
#[path = "cmd/away.rs"]
mod away;
#[path = "cmd/check_report.rs"]
mod check_report;
#[path = "cmd/compromiso.rs"]
mod compromiso;
#[path = "cmd/config.rs"]
mod config;
#[path = "cmd/control.rs"]
mod control;
#[path = "cmd/costo_fondo.rs"]
mod costo_fondo;
#[path = "cmd/db.rs"]
mod db;
#[path = "cmd/deploy.rs"]
mod deploy;
#[path = "cmd/despertar.rs"]
mod despertar;
#[cfg(test)]
#[path = "cmd/despertar_fixture.rs"]
mod despertar_fixture;
#[path = "cmd/despertar_tokens.rs"]
mod despertar_tokens;
#[path = "cmd/dev_worktree.rs"]
mod dev_worktree;
#[path = "cmd/dev_worktree_abrir.rs"]
mod dev_worktree_abrir;
#[path = "cmd/dev_worktree_aprobar.rs"]
mod dev_worktree_aprobar;
#[path = "cmd/dev_worktree_cerrar.rs"]
mod dev_worktree_cerrar;
#[path = "cmd/dev_worktree_cerrar_linea.rs"]
mod dev_worktree_cerrar_linea;
#[path = "cmd/dev_worktree_cerrar_pasos.rs"]
mod dev_worktree_cerrar_pasos;
#[path = "cmd/dev_worktree_descartar.rs"]
mod dev_worktree_descartar;
#[path = "cmd/dev_worktree_descartar_linea.rs"]
mod dev_worktree_descartar_linea;
#[path = "cmd/dev_worktree_entregar.rs"]
mod dev_worktree_entregar;
#[path = "cmd/dev_worktree_entregar_pasos.rs"]
mod dev_worktree_entregar_pasos;
#[path = "cmd/dev_worktree_fusionar.rs"]
mod dev_worktree_fusionar;
#[path = "cmd/dev_worktree_help.rs"]
mod dev_worktree_help;
#[path = "cmd/dev_worktree_integrar.rs"]
mod dev_worktree_integrar;
#[path = "cmd/dev_worktree_integrar_pr.rs"]
mod dev_worktree_integrar_pr;
#[path = "cmd/dev_worktree_mergear.rs"]
mod dev_worktree_mergear;
#[path = "cmd/dev_worktree_migrar_descartes.rs"]
mod dev_worktree_migrar_descartes;
#[path = "cmd/dev_worktree_preview.rs"]
mod dev_worktree_preview;
#[path = "cmd/dev_worktree_registrar.rs"]
mod dev_worktree_registrar;
#[path = "cmd/dev_worktree_retirar_ticket.rs"]
mod dev_worktree_retirar_ticket;
#[path = "cmd/dev_worktree_retiro.rs"]
mod dev_worktree_retiro;
#[path = "cmd/dev_worktree_retocar.rs"]
mod dev_worktree_retocar;
#[path = "cmd/dev_worktree_reubicar.rs"]
mod dev_worktree_reubicar;
#[path = "cmd/dev_worktree_revisar.rs"]
mod dev_worktree_revisar;
#[path = "cmd/dev_worktree_sin_merge.rs"]
mod dev_worktree_sin_merge;
#[path = "cmd/dev_worktree_tras_merge.rs"]
mod dev_worktree_tras_merge;
#[path = "cmd/dist.rs"]
mod dist;
#[path = "cmd/focus.rs"]
mod focus;
#[path = "cmd/focus_escrituras.rs"]
mod focus_escrituras;
#[path = "cmd/focus_revision.rs"]
mod focus_revision;
#[path = "cmd/fusionar_registro.rs"]
mod fusionar_registro;
#[path = "cmd/gate.rs"]
mod gate;
#[path = "cmd/gate_cola.rs"]
mod gate_cola;
#[path = "cmd/gate_cola_git.rs"]
mod gate_cola_git;
#[path = "cmd/gate_deliver.rs"]
mod gate_deliver;
#[path = "cmd/gate_ejecutar.rs"]
mod gate_ejecutar;
#[path = "cmd/gate_paso.rs"]
mod gate_paso;
#[path = "cmd/generar.rs"]
mod generar;
#[path = "cmd/inbox.rs"]
mod inbox;
#[path = "cmd/inbox_avisar.rs"]
mod inbox_avisar;
#[path = "cmd/inbox_encargo.rs"]
mod inbox_encargo;
#[path = "cmd/inbox_lanzar.rs"]
mod inbox_lanzar;
#[path = "cmd/inbox_relevada.rs"]
mod inbox_relevada;
#[path = "cmd/inbox_traza.rs"]
mod inbox_traza;
#[path = "cmd/lanzables.rs"]
mod lanzables;
#[path = "cmd/lanzar.rs"]
mod lanzar;
#[path = "cmd/log.rs"]
mod log;
#[path = "cmd/mandate.rs"]
mod mandate;
#[path = "cmd/maquina.rs"]
mod maquina;
#[path = "cmd/medir.rs"]
mod medir;
#[path = "cmd/metricas.rs"]
mod metricas;
#[path = "cmd/motor.rs"]
mod motor;
#[path = "cmd/motor_install.rs"]
mod motor_install;
#[path = "cmd/notice.rs"]
mod notice;
#[path = "cmd/notice_resuelto.rs"]
mod notice_resuelto;
#[path = "cmd/observar.rs"]
mod observar;
#[path = "cmd/panel_live.rs"]
mod panel_live;
#[path = "cmd/panel_muestra.rs"]
mod panel_muestra;
#[path = "cmd/payload.rs"]
mod payload;
#[path = "cmd/pendientes.rs"]
mod pendientes;
#[path = "cmd/pendientes_puente.rs"]
mod pendientes_puente;
#[path = "cmd/pendientes_secciones.rs"]
mod pendientes_secciones;
#[path = "cmd/pr_watch.rs"]
mod pr_watch;
#[path = "cmd/pulso.rs"]
mod pulso;
#[path = "cmd/pulso_vistas.rs"]
mod pulso_vistas;
#[path = "cmd/quien.rs"]
mod quien;
mod raiz;
#[path = "cmd/recursos.rs"]
mod recursos;
#[path = "cmd/request.rs"]
mod request;
#[path = "cmd/request_register.rs"]
mod request_register;
#[path = "cmd/rules.rs"]
mod rules;
#[path = "cmd/sesiones.rs"]
mod sesiones;
#[path = "cmd/signatures.rs"]
mod signatures;
#[path = "cmd/skill_al_dia.rs"]
mod skill_al_dia;
#[path = "cmd/stale_worktrees.rs"]
mod stale_worktrees;
#[path = "cmd/status.rs"]
mod status;
#[path = "cmd/status_escrituras.rs"]
mod status_escrituras;
#[path = "cmd/status_puente.rs"]
mod status_puente;
#[path = "cmd/store.rs"]
mod store;
mod tiempos;
#[path = "cmd/trinquete.rs"]
mod trinquete;
#[path = "cmd/turn_end.rs"]
mod turn_end;
#[path = "cmd/verificar.rs"]
mod verificar;
#[path = "cmd/verify.rs"]
mod verify;
#[path = "cmd/wake.rs"]
mod wake;
#[path = "cmd/wake_pm.rs"]
mod wake_pm;

/// Local plumbing exempt from the skill freshness gate (RUST-94): the old
/// PROPIOS never passed it, and these commands stay local and offline-safe
/// (the commit hook, the merge driver, editor plugins).
const EXENTOS_PUERTA: &[&str] = &[
    "config",
    "gate",
    "generar",
    "fusionar-registro",
    "verificar",
    "quien",
];

fn cli() -> Command {
    let mut toplevel = Command::new("relay")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Single entry point: every command runs natively (RUST-94)")
        .arg_required_else_help(true);
    toplevel = toplevel.subcommand(
        Command::new("log")
            .about("event log (native): import [--seco] | verify")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    toplevel = toplevel.subcommand(
        Command::new("request")
            .about("request state (native, RUST-20): transition | show | reconcile")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    toplevel = toplevel.subcommand(
        Command::new("inbox")
            .about("buzones (nativo, RUST-30): send|leer|ack|check")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // TURN-END: the Stop hook of the PO reads stdin and answers in JSON.
    toplevel = toplevel.subcommand(
        Command::new("turn-end")
            .about("Stop hook (native, TURN-END): keep a turn that closes on a promise or with a live mandate and nothing running")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-66-PR-WATCH-SCAN: the sweep tells the PO about open PRs.
    toplevel = toplevel.subcommand(
        Command::new("pr_watch")
            .about("tell the PO about open PRs once per head (native, RUST-66): <repo>")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // PY-CUT-OPENCODE: the auditor's read-only check of the last N minutes
    // (native port of `adapters/opencode/control.sh`).
    toplevel = toplevel.subcommand(
        Command::new("control")
            .about("auditor's check of the last N minutes, read-only (native, PY-CUT-OPENCODE): <repo> [minutes]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // COMPROMISO-C2: the holder's open commitments, read by the stop hook
    // and the opencode idle plugin.
    toplevel = toplevel.subcommand(
        Command::new("compromiso")
            .about("open commitments (native, COMPROMISO-C2): mios <inbox> --buzon B")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // MANDATE-CORE: standing orders as facts of the event log.
    toplevel = toplevel.subcommand(
        Command::new("mandate")
            .about("mandates (native, MANDATE-CORE): open|close|show --inbox DIR")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-31: `notice` is native bridge mode only (no Python command).
    toplevel = toplevel.subcommand(
        Command::new("notice")
            .about("routing/authorization/identity decisions (native, RUST-31): --payload-json")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RESOURCES-LIFECYCLE: `recursos barrer` is native; the sweep frees the
    // worktrees of terminal requests and of requests without a receipt.
    toplevel = toplevel.subcommand(
        Command::new("recursos")
            .about("request resources (native, RESOURCES-LIFECYCLE): barrer [--dry-run] [--json]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-32: `avisos pasar` drains the notice outbox and expires
    // obligations (native; the sweep calls it once per pass).
    toplevel = toplevel.subcommand(
        Command::new("avisos")
            .about("notices from transitions (native, RUST-32): pasar")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-93B2-HUBS-OPS B3: `alarma` is native (production alarms).
    toplevel = toplevel.subcommand(
        Command::new("alarma")
            .about("production alarms (native, RUST-93B2-HUBS-OPS): infra-interrumpida")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-50: `motor` is the sleep-discounted deadline daemon (native);
    // `tick` runs one pass, `instalar --seco` prints the single plist.
    toplevel = toplevel.subcommand(
        Command::new("motor")
            .about("deadline daemon (native, RUST-50): [run] tick | instalar [--retirar-fondo] [--seco]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-80: `panel` was native text from a photo; PANEL-SOLO-GLOBAL:
    // the live panel is native (gathering, photo and drawing; no Python
    // left) and draws only the global view.
    toplevel = toplevel.subcommand(
        Command::new("panel")
            .about("panel: live global view (native)")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-81: `pulso` derives over drained inputs (native; gathering
    // stays in the `pulse.py` bridge).
    toplevel = toplevel.subcommand(
        Command::new("pulso")
            .about("pulse derivation (native, RUST-81): foto|salud|estado|tope|sesiones --payload-json")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-84C: `observar` deriva indicadores y devs sobre el drenado
    // (nativo; el muestreo de tokens también es nativo).
    toplevel = toplevel.subcommand(
        Command::new("observar")
            .about("observability derivation (native, RUST-84C): indicadores|fila|gates-resumen|dev-filas|dev-tabla|tokens-dif --payload-json")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-ANCLA: `ancla` prints the session-start anchor natively (focus
    // text plus the pending block, same bytes as the Python command).
    toplevel = toplevel.subcommand(
        Command::new("ancla")
            .about("session anchor (native, RUST-ANCLA): [<proyecto>]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-97: `medir` es nativo (buzon y rojos-post-merge, solo lectura).
    toplevel = toplevel.subcommand(
        Command::new("maquina")
            .about("machine contract (native, MAQUINA-CONTRATO-B): render docs/MAQUINA.md from the table")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-97: `medir` es nativo (buzon y rojos-post-merge, solo lectura).
    toplevel = toplevel.subcommand(
        Command::new("medir")
            .about("mailbox and post-merge red metrics (native, RUST-97): buzon|rojos-post-merge <gestion> [...]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-82: `metricas` is native (read-only report of a management).
    toplevel = toplevel.subcommand(
        Command::new("metricas")
            .about(
                "honest metrics of a management (native, RUST-82): <gestion> [--dias N] [--json]",
            )
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-84A-1: `check_report` checks the evidence blocks of a report
    // (native; `scripts/observe/check_report.py` deleted).
    toplevel = toplevel.subcommand(
        Command::new("check_report")
            .about("report evidence blocks (native, RUST-84A-1): <report> [--run] [--only N...] [--mask REGEX...]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-84B: `signatures` derives friction detectors natively (bridge
    // only; `scripts/core/signatures.py` calls here while session_archive
    // and observe still import it).
    toplevel = toplevel.subcommand(
        Command::new("signatures")
            .about("friction signatures (native, RUST-84B): <op> --payload-json '{...}'")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-91B: `store` is the native opencode store reads (bridge only;
    // the last Python readers of `adapters/opencode/wake.py` call here).
    toplevel = toplevel.subcommand(
        Command::new("store")
            .about("opencode store reads (native, RUST-91B): <op> --payload-json '{...}'")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-92-DIST: `dist build|publish|update` is native (part A).
    toplevel = toplevel.subcommand(
        Command::new("dist")
            .about("distribution (native, RUST-92-DIST): build|publish|update")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    toplevel = toplevel.subcommand(
        Command::new("db")
            .about("read-only event database (native, DB-CONSULTAS): pedido|ticket|pr|pendientes|esquema")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // `lanzar` is native (RUST-91A-LANZADOR owns the tick loop).
    toplevel = toplevel.subcommand(
        Command::new("lanzables")
            .about("launchables (native, RUST-52): --json [--gestion DIR]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-55: `sesiones` is the native session registry (show|migrate,
    // plus `--payload-json` bridge mode for the Python shims).
    toplevel = toplevel.subcommand(
        Command::new("sesiones")
            .about("session registry (native, RUST-55): show|migrate <inbox> [--json]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-55: `wake` is native: the manual wake (two args) and `--pm`.
    toplevel = toplevel.subcommand(
        Command::new("wake")
            .about("manual wake (native, RUST-55): <inbox> <buzon> | --pm")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // PY-CUT-SWEEP-R2: `stale_worktrees` lists or reaps the worktrees a
    // finished request left behind (native; `scripts/sweep/stale_worktrees.py`
    // deleted).
    toplevel = toplevel.subcommand(
        Command::new("stale_worktrees")
            .about("stale worktree sweep (native, PY-CUT-SWEEP-R2): [repo] [--reap] [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // PY-CUT-SWEEP-R2: `skill_al_dia` brings the installed skill to
    // `origin/main` (native; `scripts/sweep/skill_sync.py` deleted).
    toplevel = toplevel.subcommand(
        Command::new("skill_al_dia")
            .about("installed skill freshness (native, PY-CUT-SWEEP-R2): <buzon> [--forzar]")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-43: `rules` is native bridge mode only (no Python command).
    toplevel = toplevel.subcommand(
        Command::new("rules")
            .about("process rules over gathered inputs (native, RUST-43): --payload-json")
            .disable_help_flag(true)
            .disable_version_flag(true)
            .arg(
                Arg::new("resto")
                    .num_args(0..)
                    .allow_hyphen_values(true)
                    .trailing_var_arg(true)
                    .action(ArgAction::Append),
            ),
    );
    // RUST-94: Python is gone, so the routed stubs are gone too. The
    // partially-native commands without an explicit registration keep a
    // catch-all stub; every other name answers the native clap error.
    // (Fully explicit commands register above; `inbox` has its own.)
    for name in [
        "archivar",
        "away",
        "build",
        "config",
        "costo_fondo",
        "despertar",
        "despliegue",
        "dev_worktree",
        "estado",
        "focus",
        "gate",
        "gate_cola",
        "lanzar",
        "pendientes",
        "publicar",
        "status",
        "trinquete",
        "update",
        "generar",
        "fusionar-registro",
        "quien",
        "verificar",
    ] {
        let texto = match name {
            "archivar" => "archive (native, RUST-70)",
            "away" => "away mode (native)",
            "build" => "dist alias (native, RUST-92)",
            "config" => "project config (native, RUST-12): show|env-cache|cache-arbol",
            "costo_fondo" => "background cost ledger (native)",
            "despertar" => "wake core (native, RUST-54)",
            "despliegue" => "deploy (native, RUST-66)",
            "dev_worktree" => "native actions plus the native help (RUST-66, RUST-68)",
            "estado" => "board readout (native, ESTADO-NATIVO): [INBOX|GESTION|PROYECTO] [--rol R]",
            "focus" => "focus (native, RUST-71)",
            "gate" => "native gate (RUST-40, RUST-41): deliver|tree-run|full|inherited",
            "gate_cola" => "merge queue (native, RUST-42): paso|ejecutar",
            "lanzar" => "launcher (native, RUST-91A)",
            "pendientes" => "pending projection (native, RUST-70)",
            "publicar" => "dist alias (native, RUST-92)",
            "status" => "board (native, RUST-70)",
            "trinquete" => "ratchet (native)",
            "update" => "dist alias (native, RUST-92)",
            "generar" => "generated tree (native, RUST-94): [proyecto]",
            "fusionar-registro" => "git merge driver (native, RUST-94): BASE OURS THEIRS [PATH]",
            "quien" => "session mailbox (native, RUST-94): [cwd] [--sesion SID]",
            "verificar" => "session gate (native, RUST-94): [proyecto]",
            _ => "native",
        };
        toplevel = toplevel.subcommand(
            Command::new(name)
                .about(texto)
                .disable_help_flag(true)
                .disable_version_flag(true)
                .arg(
                    Arg::new("resto")
                        .num_args(0..)
                        .allow_hyphen_values(true)
                        .trailing_var_arg(true)
                        .action(ArgAction::Append),
                ),
        );
    }
    toplevel
}

fn remaining(matches: &clap::ArgMatches, subcommand: &str) -> Vec<String> {
    let args: Vec<String> = matches
        .subcommand_matches(subcommand)
        .and_then(|m| m.get_many::<String>("resto"))
        .map(|v| v.cloned().collect())
        .unwrap_or_default();
    payload_de_stdin(args, std::io::stdin().lock())
}

/// PUENTE-STDIN: `--payload-json -` reads the payload from stdin, so a bridge
/// call carrying the gate ledger (13 MB) does not hit the argv limit (E2BIG).
fn payload_de_stdin(mut args: Vec<String>, mut entrada: impl std::io::Read) -> Vec<String> {
    let valor = args
        .iter()
        .position(|a| a == "--payload-json")
        .map(|i| i + 1)
        .filter(|&i| args.get(i).is_some_and(|v| v == "-"));
    if let Some(i) = valor {
        let mut texto = String::new();
        if entrada.read_to_string(&mut texto).is_ok() {
            args[i] = texto;
        }
    }
    args
}

fn main() {
    let matches = match cli().try_get_matches_from(std::env::args()) {
        Ok(m) => m,
        Err(e) => e.exit(),
    };
    let Some((subcommand, _)) = matches.subcommand() else {
        eprintln!("relay: missing subcommand (see `relay --help`)");
        tiempos::salir(2);
    };
    let canonical = subcommand;
    tiempos::empezar({
        let primero = matches
            .subcommand_matches(subcommand)
            .and_then(|m| m.get_many::<String>("resto"))
            .and_then(|mut v| v.next())
            .filter(|p| !p.starts_with(['/', '-', '.', '~']))
            .map_or(String::new(), |p| format!(" {p}"));
        format!("{canonical}{primero}")
    });
    // PY-CUT-SWEEP-R2: layer-2 skill gate (SKILL-AL-DIA-2). The installed
    // skill is verified before acting; a rejection stops the action with
    // the same `relay: …` line. RUST-94 keeps the old PROPIOS exemptions
    // for the local plumbing (`config`, `gate`, `generar`,
    // `fusionar-registro`, `verificar`, `quien` never delegated), and the
    // gate child (`gate_cola ejecutar`) runs from a snapshot, not the
    // live skill. No stdin is touched here (`remaining` may drain
    // `--payload-json -`).
    if !EXENTOS_PUERTA.contains(&canonical) {
        let primero = matches
            .subcommand_matches(subcommand)
            .and_then(|m| m.get_many::<String>("resto"))
            .and_then(|mut v| v.next())
            .cloned()
            .unwrap_or_default();
        let hijo_del_gate = canonical == "gate_cola" && primero == "ejecutar";
        if !hijo_del_gate {
            let veredicto = skill_al_dia::verify(None, None, false);
            if let Some(rechazo) = veredicto.rejection {
                eprintln!("relay: {rechazo}");
                tiempos::salir(1);
            }
        }
    }

    match canonical {
        // RUST-21: `log import [--seco]` is native; any other `log ...` is misuse.
        "log" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(log::run(&args));
        }
        // RUST-20: `request transition|show` is native.
        "request" => {
            let args = remaining(&matches, subcommand);
            // RUST-62: `register-pr --payload-json` is bridge mode already here.
            if args.first().is_some_and(|a| a == "register-pr") {
                tiempos::salir(request_register::ejecutar(&args[1..]));
            }
            // RUST-66: `request deploy` reads the hosted deploy from GitHub.
            if args.first().is_some_and(|a| a == "deploy") {
                tiempos::salir(deploy::request(&args[1..]));
            }
            // RUST-66 (3a/2): `request line` answers the line readers (temporary
            // bridge, owner exception to D-329; deleted when tramo 3 closes).
            if args.first().is_some_and(|a| a == "line") {
                tiempos::salir(request::line(&args[1..]));
            }
            // RUST-64: `request close` is native bridge mode (same signature).
            if args.first().is_some_and(|a| a == "close") {
                tiempos::salir(request::close(&args[1..]));
            }
            // RUST-22: `--payload-json` enables bridge mode (same signature).
            // RUST-25B: `show` reads through the same bridge (`request show`).
            if args.iter().any(|a| a == "--payload-json") {
                match args.first().map(String::as_str) {
                    Some("show") => tiempos::salir(payload::mostrar(&args)),
                    _ => tiempos::salir(payload::transicionar(&args)),
                }
            }
            match args.first().map(String::as_str) {
                Some("transition") => tiempos::salir(request::transition(&args[1..])),
                Some("register-pr") => tiempos::salir(request_register::ejecutar(&args[1..])),
                Some("show") => tiempos::salir(request::show(&args[1..])),
                Some("close") => tiempos::salir(request::close(&args[1..])),
                // REQUEST-STATES-CLEAN C7: `reconcile --dry-run` lists, without
                // it projects the event state (the PO reviews the dry run first).
                Some("reconcile") => tiempos::salir(request::reconcile(&args[1..])),
                _ => {
                    eprintln!(
                        "usage: relay request <transition|register-pr|show|close|reconcile> ..."
                    );
                    tiempos::salir(2);
                }
            }
        }
        // RUST-41: `gate --payload-json` enables bridge mode (same signature).
        "gate" => {
            let args = remaining(&matches, subcommand);
            // PY-RESIDUO-GATE-ADAPTERS: native Python unittest runner
            // as a gate phase (`relay gate python-unittest ...`).
            if args.first().map(String::as_str) == Some("python-unittest") {
                tiempos::salir(gate::python_unittest(&args[1..]));
            }
            if args.iter().any(|a| a == "--payload-json") {
                tiempos::salir(gate::ejecutar(&args));
            }
            if args.first().map(String::as_str) == Some("deliver") {
                tiempos::salir(gate_deliver::ejecutar(&args[1..], false));
            }
            if args.first().map(String::as_str) == Some("tree-run") {
                tiempos::salir(gate_deliver::tree_run(&args[1..]));
            }
            if args.first().map(String::as_str) == Some("full") {
                tiempos::salir(gate_deliver::ejecutar(&args[1..], true));
            }
            if args.first().map(String::as_str) == Some("inherited") {
                tiempos::salir(gate_deliver::inherited(&args[1..]));
            }
        }
        // RUST-31: `notice --payload-json` enables bridge mode (same signature).
        "notice" => {
            let args = remaining(&matches, subcommand);
            if args.iter().any(|a| a == "--payload-json") {
                tiempos::salir(notice::run(&args));
            }
        }
        // RUST-42: `gate_cola --payload-json` enables bridge mode (same signature).
        "gate_cola" => {
            let args = remaining(&matches, subcommand);
            if args.iter().any(|a| a == "--payload-json") {
                tiempos::salir(gate_cola::ejecutar(&args));
            }
            // GATE-PASO: the queue moves by one native step, no drainer waits.
            if args.first().is_some_and(|a| a == "paso") {
                tiempos::salir(gate_paso::run(&args[1..]));
            }
            // PY-CUT-R1A: the worker is native (dispatch over the native
            // callees); the Python shim only execs this same binary.
            if args.first().is_some_and(|a| a == "ejecutar") {
                tiempos::salir(gate_ejecutar::run(&args));
            }
        }
        // RUST-55: `sesiones` is native (registry verbs and bridge mode).
        "sesiones" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(sesiones::run(&args));
        }
        // RUST-91B: `store` is the native opencode store reads (bridge only).
        "store" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(store::run(&args));
        }
        // RUST-55: `wake` is fully native; no shape routes to Python.
        "wake" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(wake::run(&args));
        }
        // RUST-43: `rules --payload-json` enables bridge mode (same signature).
        "rules" => {
            let args = remaining(&matches, subcommand);
            if args.iter().any(|a| a == "--payload-json") {
                tiempos::salir(rules::ejecutar(&args));
            }
        }
        // PANEL-SOLO-GLOBAL: `panel` is the native live global view.
        "panel" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(panel_live::run(&args));
        }
        // RUST-84B: `signatures` is native bridge mode only.
        "signatures" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(signatures::run(&args));
        }
        // RUST-84A-1: `check_report` is native end to end.
        "check_report" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(check_report::run(&args));
        }
        // RESOURCES-LIFECYCLE: `recursos barrer` is native (one-time sweep).
        "recursos" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(recursos::run(&args));
        }
        // RUST-ANCLA: `ancla` is native end to end (anchor plus block).
        "ancla" => tiempos::salir(ancla::run(&remaining(&matches, subcommand))),
        // RUST-97: `medir` is native end to end.
        "medir" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(medir::run(&args));
        }
        // MAQUINA-CONTRATO-B: `maquina` renders the contract doc natively.
        "maquina" => tiempos::salir(maquina::run(&remaining(&matches, subcommand))),
        // RUST-82: `metricas` is native end to end.
        "metricas" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(metricas::run(&args));
        }
        // RUST-81: `pulso foto|...` is native over a drained payload.
        "pulso" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(pulso::run(&args));
        }
        // RUST-84C: `observar` is native bridge mode (same signature).
        "observar" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(observar::run(&args));
        }
        // RUST-12: `config show` is native; the rest of `config` stays in
        // Python until its ticket. RUST-93B4: `--payload-json` serves the
        // gate bridge (`board_gate.valores`).
        "config" => {
            let args = remaining(&matches, subcommand);
            if args.iter().any(|a| a == "--payload-json") {
                tiempos::salir(config::puente(&args));
            }
            if args.first().is_some_and(|a| a == "show") {
                tiempos::salir(config::mostrar(&args[1..]));
            }
            if args.first().is_some_and(|a| a == "env-cache") {
                tiempos::salir(config::env_cache(&args[1..]));
            }
            if args.first().is_some_and(|a| a == "cache-arbol") {
                tiempos::salir(config::cache_arbol(&args[1..]));
            }
        }
        // RUST-32: `avisos pasar` is native (single call point for the sweep).
        "avisos" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(avisos::run(&args));
        }
        // RUST-93B2-HUBS-OPS B3: `alarma` is native (no Python logic).
        "alarma" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(alarma::run(&args));
        }
        // RUST-52: `lanzables --json` is native; `--payload-json` serves
        // the Python bridges.
        "lanzables" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(lanzables::run(&args));
        }
        // PY-CUT-LAUNCHER-BOARD: the background cost ledger is native
        // (`resumen` aggregates, `anotar` appends, `--payload-json`
        // serves the Python callers through `costo.anotar`).
        "costo_fondo" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(costo_fondo::run(&args));
        }
        // RUST-91A-LANZADOR: the launcher consumer and its dev watcher.
        "lanzar" => tiempos::salir(lanzar::run(&remaining(&matches, subcommand))),
        // RUST-92-DIST: `dist build|publish|update` is native (part A).
        "dist" => tiempos::salir(dist::run(&remaining(&matches, subcommand))),
        // RUST-DIST-AWAY: `publicar|update|build` are direct aliases of the
        // native `dist` subcommands (same flags, no logic rewritten).
        "publicar" | "update" | "build" => {
            tiempos::salir(dist::alias(canonical, &remaining(&matches, subcommand)))
        }
        // RUST-DIST-AWAY: `away on|off|status|merge` is native (no bridge).
        "away" => tiempos::salir(away::run(&remaining(&matches, subcommand))),
        // RUST-DIST-AWAY: `trinquete list|suite` is native (no bridge).
        "trinquete" => tiempos::salir(trinquete::run(&remaining(&matches, subcommand))),
        // RUST-50: `motor` is native (daemon, tick, install preview).
        // The Python background keeps running until RUST-53A retires it;
        // both daemons own disjoint data.
        "motor" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(motor::run(&args));
        }
        // RUST-30: `inbox send|leer|ack|check` es nativo y es el único escritor
        // de `inbox/*.md`. El modo `--payload-json` atiende a los puentes Python.
        // Other actions (`hook`, `pending`, `registrar`, `relevada`)
        // still live in Python and fall through to the router.
        // `inbox lanzar` is native (RUST-91A-LANZADOR).
        // RUST-66: `despliegue` is native (deploy.py deleted).
        // RUST-70-STATUS: the board is native end to end.
        "status" => tiempos::salir(status::run(&remaining(&matches, subcommand))),
        // RUST-70-STATUS: the pending projection is native (read-only).
        "pendientes" => tiempos::salir(pendientes::run(&remaining(&matches, subcommand))),
        // ESTADO-NATIVO: the Python `estado` is gone; it maps onto `pendientes`.
        "estado" => tiempos::salir(pendientes::estado(&remaining(&matches, subcommand))),
        // RUST-70-STATUS (RUST-71-FOCO): focus files are native.
        "focus" => tiempos::salir(focus::run(&remaining(&matches, subcommand))),
        // RUST-70-STATUS (RUST-72-ARCHIVO): the archive is native.
        "archivar" => tiempos::salir(archivar::run(&remaining(&matches, subcommand))),
        "despliegue" => tiempos::salir(deploy::cli(&remaining(&matches, subcommand))),
        // DB-CONSULTAS-B: `db` is native end to end (read-only queries).
        "db" => tiempos::salir(db::run(&remaining(&matches, subcommand))),
        "turn-end" => tiempos::salir(turn_end::run(&remaining(&matches, subcommand))),
        "compromiso" => tiempos::salir(compromiso::run(&remaining(&matches, subcommand))),
        "mandate" => tiempos::salir(mandate::run(&remaining(&matches, subcommand))),
        "pr_watch" => tiempos::salir(pr_watch::run(&remaining(&matches, subcommand))),
        // PY-CUT-OPENCODE: `control` is native (control.sh deleted).
        "control" => tiempos::salir(control::run(&remaining(&matches, subcommand))),
        // RUST-66 paso 2 (A2): `dev_worktree linea podar-remotas|sincronizar`
        // are native; every other action routes to Python.
        "dev_worktree" => {
            let args = remaining(&matches, subcommand);
            if dev_worktree::is_native(&args) {
                tiempos::salir(dev_worktree::run(&args));
            }
            // DW-AYUDA-NATIVOS: a missing or unknown action answers here with
            // the native help (every live action, one per line). Known actions
            // still routed to Python fall through to the router below.
            if args.is_empty() || !dev_worktree_help::is_known(&args) {
                let wants_help = args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h");
                if !wants_help {
                    let shown = args
                        .iter()
                        .take(2)
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(" ");
                    eprintln!("error: unknown dev_worktree action '{shown}'");
                }
                eprint!("{}", dev_worktree_help::help());
                tiempos::salir(2);
            }
        }
        "despertar" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(despertar::run(&args));
        }
        "inbox" => {
            let args = remaining(&matches, subcommand);
            if inbox::is_native(&args) {
                tiempos::salir(inbox::run(&args));
            }
        }
        // PY-CUT-SWEEP-R2: `stale_worktrees` is native end to end (the sweep
        // ports `scripts/sweep/stale_worktrees.py` whole, no Python left).
        "stale_worktrees" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(stale_worktrees::run(&args));
        }
        // PY-CUT-SWEEP-R2: `skill_al_dia` is native end to end (fetch plus
        // gate, then one line out). `--forzar` still advances the owning
        // checkout first (CHECKOUT-TRAS-MERGE-MANO), best-effort.
        "skill_al_dia" => {
            let args = remaining(&matches, subcommand);
            skill_al_dia::avanzar_si_forzar(&args);
            tiempos::salir(skill_al_dia::run(&args));
        }
        // RUST-94: the last Python commands go native with the cut.
        "generar" => {
            tiempos::salir(generar::run(&remaining(&matches, subcommand)));
        }
        "fusionar-registro" => {
            tiempos::salir(fusionar_registro::run(&remaining(&matches, subcommand)));
        }
        "quien" => {
            tiempos::salir(quien::run(&remaining(&matches, subcommand)));
        }
        "verificar" => {
            tiempos::salir(verificar::run(&remaining(&matches, subcommand)));
        }
        _ => {}
    }

    let args = remaining(&matches, subcommand);
    let primero = args.first().cloned().unwrap_or_default();
    let detalle = if primero.is_empty() || primero.starts_with('-') {
        canonical.to_string()
    } else {
        format!("{canonical} {primero}")
    };
    eprintln!("error: unrecognized subcommand '{detalle}'\n\nUsage: relay [COMMAND]\n\nFor more information, try '--help'.");
    tiempos::salir(2);
}

#[cfg(test)]
mod tests_payload_stdin {
    use super::payload_de_stdin;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn dash_reads_the_payload_from_stdin() {
        let args = payload_de_stdin(v(&["--payload-json", "-"]), &b"{\"op\":\"x\"}"[..]);
        assert_eq!(args, v(&["--payload-json", "{\"op\":\"x\"}"]));
    }

    #[test]
    fn inline_payload_is_left_alone() {
        let args = payload_de_stdin(v(&["--payload-json", "{}"]), &b"ignored"[..]);
        assert_eq!(args, v(&["--payload-json", "{}"]));
    }
}
