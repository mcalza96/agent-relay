//! `relay` binary.
//!
//! Unknown subcommand answers native help error (clap). English surface
//! only; no alias names route anywhere.
#![forbid(unsafe_code)]
use clap::{Arg, ArgAction, Command};

#[path = "cmd/alarma.rs"]
mod alarma;
#[path = "cmd/ancla.rs"]
mod ancla;
#[path = "cmd/archivar.rs"]
mod archivar;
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
#[path = "cmd/borde.rs"]
mod borde;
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
#[path = "cmd/dev_worktree_aprobar.rs"]
mod dev_worktree_aprobar;
#[path = "cmd/dev_worktree_cerrar.rs"]
mod dev_worktree_cerrar;
#[path = "cmd/dev_worktree_descartar.rs"]
mod dev_worktree_descartar;
#[path = "cmd/dev_worktree_entregar.rs"]
mod dev_worktree_entregar;
#[path = "cmd/dev_worktree_entregar_encolado.rs"]
mod dev_worktree_entregar_encolado;
#[path = "cmd/dev_worktree_entregar_pasos.rs"]
mod dev_worktree_entregar_pasos;
#[path = "cmd/dev_worktree_entregar_probar.rs"]
mod dev_worktree_entregar_probar;
#[path = "cmd/dev_worktree_help.rs"]
mod dev_worktree_help;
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
#[path = "cmd/gate_deliver.rs"]
mod gate_deliver;
#[path = "cmd/gate_ejecutar.rs"]
mod gate_ejecutar;
#[path = "cmd/gate_paso.rs"]
mod gate_paso;
#[path = "cmd/gate_tests_avisar.rs"]
mod gate_tests_avisar;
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
#[path = "cmd/init.rs"]
mod init;
#[path = "cmd/lanzables.rs"]
mod lanzables;
#[path = "cmd/lanzar.rs"]
mod lanzar;
#[path = "cmd/lectura.rs"]
mod lectura;
#[path = "cmd/log.rs"]
mod log;
#[path = "cmd/mandate.rs"]
mod mandate;
#[path = "cmd/mapa.rs"]
mod mapa;
#[path = "cmd/mapa_compactacion.rs"]
mod mapa_compactacion;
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
#[path = "cmd/panel_live.rs"]
mod panel_live;
#[cfg(test)]
#[path = "cmd/panel_live_fixture.rs"]
mod panel_live_fixture;
#[path = "cmd/panel_muestra.rs"]
mod panel_muestra;
#[path = "cmd/pendientes.rs"]
mod pendientes;
#[path = "cmd/pendientes_secciones.rs"]
mod pendientes_secciones;
#[path = "cmd/pr_watch.rs"]
mod pr_watch;
#[path = "cmd/presupuesto.rs"]
mod presupuesto;
#[path = "cmd/pulso.rs"]
mod pulso;
#[path = "cmd/pulso_vistas.rs"]
mod pulso_vistas;
#[path = "cmd/quien.rs"]
mod quien;
#[path = "cmd/tests.rs"]
mod tests;
use relay_core::raiz;
#[path = "cmd/orca.rs"]
mod orca;
#[path = "cmd/recursos.rs"]
mod recursos;
#[path = "cmd/registrar.rs"]
mod registrar;
#[path = "cmd/rendimiento.rs"]
mod rendimiento;
#[path = "cmd/request.rs"]
mod request;
#[path = "cmd/resolve.rs"]
mod resolve;
mod salida;
#[path = "cmd/scan.rs"]
mod scan;
#[path = "cmd/sesiones.rs"]
mod sesiones;
#[path = "cmd/skill_al_dia.rs"]
mod skill_al_dia;
#[path = "cmd/stale_worktrees.rs"]
mod stale_worktrees;
#[path = "cmd/status.rs"]
mod status;
#[path = "cmd/status_escrituras.rs"]
mod status_escrituras;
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

/// HEAD this binary was built from, baked at compile time by `publish`
/// (`RELAY_BUILD_HEAD`); empty when built without it. Cargo tracks the
/// variable in dep-info, so changing it recompiles.
const BUILD_HEAD: Option<&str> = option_env!("RELAY_BUILD_HEAD");

/// Local plumbing exempt from the skill freshness gate: these stay local
/// and offline-safe (commit hook, merge driver, editor plugins).
const EXENTOS_PUERTA: &[&str] = &[
    "config",
    "gate",
    "generar",
    // MAPA-EXPLORACION: the guard calls `mapa racha` on every dev read;
    // a freshness check there would fail the map (and slow every read)
    // whenever the skill copy lags, so it stays local plumbing.
    "mapa",
    // LECTURA-ACOTADA: the guard calls `lectura decidir` before every dev
    // read; same fail-open local plumbing as `mapa racha` above.
    "lectura",
    // TESTS-EN-EL-HOOK: the guard calls `tests resumen` after every dev test
    // run; same fail-open local plumbing.
    "tests",
    // ESCANEO-ACOTADO: the guard calls `scan decidir` before every dev
    // shell command; same fail-open local plumbing.
    "scan",
    "fusionar-registro",
    "verificar",
    "quien",
    "init",
    "registrar",
    // ORCA-ADAPTER: opens viewer tabs only; it changes no relay state.
    "orca",
];

fn cli() -> Command {
    let mut toplevel = Command::new("relay")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Single entry point: every command runs natively")
        .arg(
            Arg::new("build-head")
                .long("build-head")
                .help("Print the HEAD this binary was built from and exit")
                .action(ArgAction::SetTrue),
        )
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
            .about("request state (native): transition | show | reconcile | reparar-mergeada")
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
        Command::new("resolve")
            .about("supervisor exit from an escalated order (native): <inbox> <pedido> approve | return \"<motivo>\" | discard \"<motivo>\"")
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
            .about("buzones (native): send|leer|ack|check")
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
        Command::new("turn-end")
            .about("Stop hook (native): keep a turn that closes on a promise or with a live mandate and nothing running")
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
        Command::new("pr_watch")
            .about("tell the PO about open PRs once per head (native): <repo>")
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
        Command::new("control")
            .about("auditor's check of the last N minutes, read-only (native): <repo> [minutes]")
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
    // MAPA-COMPACTACION: post-compaction code map, asked by the opencode
    // adapter on its context hook for dev sessions.
    toplevel = toplevel.subcommand(
        Command::new("mapa-compactacion")
            .about("post-compaction code map (native, MAPA-COMPACTACION): <inbox> --sesion <sid> --worktree <dir>")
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
            .about("open commitments (native): mios <inbox> --buzon B")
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
        Command::new("mandate")
            .about("mandates (native): open|close|show --inbox DIR")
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
        Command::new("recursos")
            .about("request resources (native): barrer [--dry-run] [--json]")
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
        Command::new("avisos")
            .about("notices from transitions (native): pasar")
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
        Command::new("alarma")
            .about("production alarms (native): infra-interrumpida")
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
        Command::new("motor")
            .about("deadline daemon (native): [run] tick | instalar [--retirar-fondo] [--seco]")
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
    toplevel = toplevel.subcommand(
        Command::new("ancla")
            .about("session anchor (native): [<proyecto>]")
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
        Command::new("maquina")
            .about("machine contract (native): render docs/MAQUINA.md from the table")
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
        Command::new("medir")
            .about("mailbox and post-merge red metrics (native): buzon|rojos-post-merge <gestion> [...]")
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
        Command::new("rendimiento")
            .about("read-only snapshot of time and resource use (native): <gestion> [--dias N] [--desde FECHA] [--json]")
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
        Command::new("presupuesto")
            .about("tokens per dev intento and per PM per day (read-only): <gestion> [--dias N] [--json]")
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
        Command::new("metricas")
            .about("honest metrics of a management (native): <gestion> [--dias N] [--json]")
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
        Command::new("check_report")
            .about(
                "report evidence blocks (native): <report> [--run] [--only N...] [--mask REGEX...]",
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
    toplevel = toplevel.subcommand(
        Command::new("dist")
            .about("distribution (native): build|publish|update")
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
            .about("read-only event database (native): pedido|ticket|pr|pendientes|esquema")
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
        Command::new("lanzables")
            .about("launchables (native): --json [--gestion DIR]")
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
        Command::new("sesiones")
            .about("session registry (native): show|migrate <inbox> [--json]")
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
        Command::new("wake")
            .about("manual wake (native): <inbox> <buzon> | --pm")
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
        Command::new("stale_worktrees")
            .about("stale worktree sweep (native): [repo] [--reap] [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]")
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
        Command::new("skill_al_dia")
            .about("installed skill freshness (native): <buzon> [--forzar]")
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
    // Commands without explicit registration keep a catch-all stub; every
    // other name answers the native clap error.
    for name in [
        "archivar",
        "away",
        "borde",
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
        "lectura",
        "tests",
        "mapa",
        "pendientes",
        "publicar",
        "install",
        "scan",
        "status",
        "trinquete",
        "update",
        "generar",
        "fusionar-registro",
        "quien",
        "init",
        "registrar",
        "verificar",
        "orca",
    ] {
        let texto = match name {
            "archivar" => "archive (native)",
            "away" => "away mode (native)",
            "borde" => "inactivity edge and agent state report (native): <inbox> --sesion <sid> --estado idle|working|waiting [--pid <pid>]",
            "build" => "dist alias (native)",
            "config" => "project config (native): show|env-cache|cache-arbol",
            "costo_fondo" => "background cost ledger (native)",
            "despertar" => "wake core (native)",
            "despliegue" => "deploy (native)",
            "dev_worktree" => "native actions plus the native help",
            "estado" => "board readout (native): [INBOX|GESTION|PROYECTO] [--rol R] [--json]",
            "focus" => "focus (native)",
            "gate" => "native gate: deliver|tree-run|full|inherited",
            "gate_cola" => "merge queue (native): paso|ejecutar",
            "lanzar" => "launcher (native)",
            "lectura" => "bounded-read verdict (native): decidir",
            "tests" => "dev test-run summary (native): resumen --log FILE --worktree DIR --comando CMD",
            "mapa" => "exploration map query + read streak (native): consulta|racha",
            "pendientes" => "pending projection (native)",
            "publicar" => "dist alias (native)",
            "install" => "dist alias (native): [PROJECT]",
            "scan" => "bounded-scan verdict (native): decidir",
            "status" => "board (native)",
            "trinquete" => "ratchet (native)",
            "update" => "dist alias (native)",
            "generar" => "generated tree (native): [proyecto]",
            "fusionar-registro" => "git merge driver (native): BASE OURS THEIRS [PATH]",
            "quien" => "session mailbox (native): [cwd] [--sesion SID]",
            "init" => "create a management directory (native, idempotent): <gestion>",
            "registrar" => {
                "register this session (native): --rol <rol> [--harness H] [--sesion ID]"
            }
            "verificar" => "session gate (native): [proyecto]",
            "orca" => {
                "Orca surface (native): vistas <inbox> opens one tab per registered PM session (`PM <buzon>`), idempotent"
            }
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
    matches
        .subcommand_matches(subcommand)
        .and_then(|m| m.get_many::<String>("resto"))
        .map(|v| v.cloned().collect())
        .unwrap_or_default()
}

/// True when `resto` asks for help: any `--help`/`-h` token before `--`
/// is help and never executes, whatever precedes it. The dispatch does not
/// know which options take a value — `--retirar-fondo` is boolean, so
/// `motor instalar --retirar-fondo --help` is help, not its value — and
/// treating every `-`-token as value-taking let `--help` be consumed as
/// one. What follows `--` belongs to the wrapped program
/// (`recursos slot … -- cargo --help`) and is never ours. Resolved once,
/// here, so no command can execute on `--help`.
fn pide_ayuda(resto: &[String]) -> bool {
    for token in resto {
        if token == "--" {
            return false;
        }
        if token == "--help" || token == "-h" {
            return true;
        }
    }
    false
}

/// The help `relay <canonical> --help` prints: the command's native text
/// where one is already pinned (motor, inbox, wake, dev_worktree), the
/// clap subcommand help everywhere else.
fn texto_ayuda(canonical: &str) -> String {
    let texto = match canonical {
        "motor" => format!("{}\n", motor::USO),
        "inbox" => inbox::AYUDA.to_string(),
        "wake" => format!("{}\n", wake::AYUDA),
        "dev_worktree" => dev_worktree_help::help().to_string(),
        _ => {
            let mut mando = cli();
            match mando.find_subcommand_mut(canonical) {
                Some(sub) => sub.render_help().to_string(),
                None => format!("usage: relay {canonical}\n"),
            }
        }
    };
    if texto.ends_with('\n') {
        texto
    } else {
        format!("{texto}\n")
    }
}

fn main() {
    let matches = match cli().try_get_matches_from(std::env::args()) {
        Ok(m) => m,
        Err(e) => e.exit(),
    };
    // Answered before the freshness gate: the gate itself asks the installed
    // binary this question, and a stale binary may not be able to answer.
    if matches.get_flag("build-head") {
        println!("{}", BUILD_HEAD.unwrap_or(""));
        return;
    }
    let Some((subcommand, _)) = matches.subcommand() else {
        eprintln!("relay: missing subcommand (see `relay --help`)");
        tiempos::salir(2);
    };
    let canonical = subcommand;
    let resto: Vec<String> = matches
        .subcommand_matches(subcommand)
        .and_then(|m| m.get_many::<String>("resto"))
        .map(|v| v.cloned().collect())
        .unwrap_or_default();
    tiempos::empezar(canonical, &resto);
    // `--help`/`-h` never executes, in any command: answered here, once,
    // before the freshness gate and before routing, so the help cannot
    // start, write or advance anything. `dev_worktree` with a known action
    // answers here too, with that action's usage (the same text the bare
    // action prints today, stderr/exit 2), or the general help when the
    // action has none — never its router, which would execute a complete
    // invocation (`entregar <root> --pedido ID --commit SHA --help`).
    if pide_ayuda(&resto) {
        if canonical == "dev_worktree" {
            if let Some(uso) = dev_worktree_help::usage(&resto) {
                eprintln!("{uso}");
                tiempos::salir(2);
            }
        }
        print!("{}", texto_ayuda(canonical));
        tiempos::salir(0);
    }
    // Skill freshness gate before acting, except EXENTOS_PUERTA above.
    // Rejection stops the action with the same `relay: …` line. Gate child
    // (`gate_cola ejecutar`) runs from a snapshot, not the live skill.
    if !EXENTOS_PUERTA.contains(&canonical) {
        let primero = resto.first().cloned().unwrap_or_default();
        // Queue-stepping plumbing never freshness-gates: `ejecutar`
        // already skips (snapshot), and the woken `paso` daemon must not
        // contend or pre-advance the detached skill advance
        // (MERGE-CIERRA-ANTES-DE-SKILL: the fondo run below notes the
        // single row; a silent pre-advance here would eat it).
        let cola = canonical == "gate_cola" && (primero == "ejecutar" || primero == "paso");
        // The detached advance is the accounted advancer itself: gating
        // it would advance silently here and leave the fondo run with
        // nothing to note.
        let fondo = canonical == "skill_al_dia" && resto.iter().any(|a| a == "--fondo");
        if !cola && !fondo {
            let veredicto = skill_al_dia::verify(None, None, false);
            if let Some(rechazo) = veredicto.rejection {
                eprintln!("relay: {rechazo}");
                tiempos::salir(1);
            }
        }
    }

    match canonical {
        "log" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(log::run(&args));
        }
        "request" => {
            let args = remaining(&matches, subcommand);
            match args.first().map(String::as_str) {
                Some("transition") => tiempos::salir(request::transition(&args[1..])),
                Some("show") => tiempos::salir(request::show(&args[1..])),
                Some("reparar-mergeada") => tiempos::salir(request::reparar_mergeada(&args[1..])),
                // `reconcile --dry-run` lists; without it projects event state
                // (PO reviews the dry run first).
                Some("reconcile") => tiempos::salir(request::reconcile(&args[1..])),
                _ => {
                    eprintln!(
                        "usage: relay request <transition|show|reconcile|reparar-mergeada> ..."
                    );
                    tiempos::salir(2);
                }
            }
        }
        "resolve" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(resolve::run(&args));
        }
        "gate" => {
            let args = remaining(&matches, subcommand);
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
            if args.first().map(String::as_str) == Some("tests-avisar") {
                tiempos::salir(gate_tests_avisar::run(&args[1..]));
            }
        }

        "gate_cola" => {
            let args = remaining(&matches, subcommand);
            // One queue step per call; no drainer waits.
            if args.first().is_some_and(|a| a == "paso") {
                tiempos::salir(gate_paso::run(&args[1..]));
            }
            if args.first().is_some_and(|a| a == "ejecutar") {
                tiempos::salir(gate_ejecutar::run(&args));
            }
        }
        "sesiones" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(sesiones::run(&args));
        }

        "wake" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(wake::run(&args));
        }

        "panel" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(panel_live::run(&args));
        }

        "check_report" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(check_report::run(&args));
        }
        "recursos" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(recursos::run(&args));
        }
        "ancla" => tiempos::salir(ancla::run(&remaining(&matches, subcommand))),
        "medir" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(medir::run(&args));
        }
        "rendimiento" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(rendimiento::run(&args));
        }
        "maquina" => tiempos::salir(maquina::run(&remaining(&matches, subcommand))),
        // MAPA-EXPLORACION: `mapa consulta|racha` is native and fail-open.
        "mapa" => tiempos::salir(mapa::run(&remaining(&matches, subcommand))),
        // LECTURA-ACOTADA: `lectura decidir` is native and fail-open.
        "lectura" => tiempos::salir(lectura::run(&remaining(&matches, subcommand))),
        // TESTS-EN-EL-HOOK: `tests resumen` is native and fail-open.
        "tests" => tiempos::salir(tests::run(&remaining(&matches, subcommand))),
        // ESCANEO-ACOTADO: `scan decidir` is native and fail-open.
        "scan" => tiempos::salir(scan::run(&remaining(&matches, subcommand))),
        "metricas" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(metricas::run(&args));
        }

        "config" => {
            let args = remaining(&matches, subcommand);
            if args.first().is_some_and(|a| a == "gate-values") {
                tiempos::salir(config::gate_values(&args[1..]));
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
        "avisos" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(avisos::run(&args));
        }
        "alarma" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(alarma::run(&args));
        }
        "lanzables" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(lanzables::run(&args));
        }
        "costo_fondo" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(costo_fondo::run(&args));
        }
        "lanzar" => tiempos::salir(lanzar::run(&remaining(&matches, subcommand))),
        "dist" => tiempos::salir(dist::run(&remaining(&matches, subcommand))),
        "publicar" | "update" | "build" | "install" => {
            tiempos::salir(dist::alias(canonical, &remaining(&matches, subcommand)))
        }
        "away" => tiempos::salir(away::run(&remaining(&matches, subcommand))),
        "borde" => tiempos::salir(borde::run(&remaining(&matches, subcommand))),
        "trinquete" => tiempos::salir(trinquete::run(&remaining(&matches, subcommand))),
        "presupuesto" => tiempos::salir(presupuesto::run(&remaining(&matches, subcommand))),
        "motor" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(motor::run(&args));
        }
        "status" => tiempos::salir(status::run(&remaining(&matches, subcommand))),
        "pendientes" => tiempos::salir(pendientes::run(&remaining(&matches, subcommand))),
        "estado" => tiempos::salir(pendientes::estado(&remaining(&matches, subcommand))),
        "focus" => tiempos::salir(focus::run(&remaining(&matches, subcommand))),
        "archivar" => tiempos::salir(archivar::run(&remaining(&matches, subcommand))),
        "despliegue" => tiempos::salir(deploy::cli(&remaining(&matches, subcommand))),
        "db" => tiempos::salir(db::run(&remaining(&matches, subcommand))),
        "turn-end" => tiempos::salir(turn_end::run(&remaining(&matches, subcommand))),
        "compromiso" => tiempos::salir(compromiso::run(&remaining(&matches, subcommand))),
        "mapa-compactacion" => {
            tiempos::salir(mapa_compactacion::run(&remaining(&matches, subcommand)))
        }
        "mandate" => tiempos::salir(mandate::run(&remaining(&matches, subcommand))),
        "pr_watch" => tiempos::salir(pr_watch::run(&remaining(&matches, subcommand))),
        "control" => tiempos::salir(control::run(&remaining(&matches, subcommand))),
        "dev_worktree" => {
            let args = remaining(&matches, subcommand);
            if dev_worktree::is_native(&args) {
                tiempos::salir(dev_worktree::run(&args));
            }
            // Missing or unknown action answers with native help (every live
            // action, one per line); known actions fall through below.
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
        "stale_worktrees" => {
            let args = remaining(&matches, subcommand);
            tiempos::salir(stale_worktrees::run(&args));
        }
        "skill_al_dia" => {
            let args = remaining(&matches, subcommand);
            skill_al_dia::avanzar_si_forzar(&args);
            tiempos::salir(skill_al_dia::run(&args));
        }
        "generar" => {
            tiempos::salir(generar::run(&remaining(&matches, subcommand)));
        }
        "fusionar-registro" => {
            tiempos::salir(fusionar_registro::run(&remaining(&matches, subcommand)));
        }
        "init" => {
            tiempos::salir(init::run(&remaining(&matches, subcommand)));
        }
        "registrar" => {
            tiempos::salir(registrar::run(&remaining(&matches, subcommand)));
        }
        "quien" => {
            tiempos::salir(quien::run(&remaining(&matches, subcommand)));
        }
        "verificar" => {
            tiempos::salir(verificar::run(&remaining(&matches, subcommand)));
        }
        "orca" => {
            tiempos::salir(orca::run(&remaining(&matches, subcommand)));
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
mod pruebas_ayuda {
    use super::pide_ayuda;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn ayuda_en_cualquier_posicion_antes_de_la_doble_barra() {
        assert!(pide_ayuda(&v(&["--help"])));
        assert!(pide_ayuda(&v(&["instalar", "--help"])));
        assert!(pide_ayuda(&v(&["instalar", "-h"])));
        assert!(pide_ayuda(&v(&["--root=base", "--help"])));
    }

    #[test]
    fn lo_que_sigue_a_la_doble_barra_es_del_programa_envuelto() {
        assert!(!pide_ayuda(&v(&["slot", "x", "--", "cargo", "--help"])));
        assert!(!pide_ayuda(&v(&["--", "--help"])));
    }

    #[test]
    fn un_flag_booleano_no_consume_la_ayuda() {
        // `--retirar-fondo` is boolean: `--help` after it is help, not a
        // value. The dispatch knows no option arities, so any `--help`/`-h`
        // before `--` asks for help (`--root --help` included).
        assert!(pide_ayuda(&v(&["instalar", "--retirar-fondo", "--help"])));
        assert!(pide_ayuda(&v(&["instalar", "--retirar-fondo", "-h"])));
        assert!(pide_ayuda(&v(&[
            "anotar", "--root", "--help", "--tarea", "s"
        ])));
        assert!(!pide_ayuda(&v(&["sin", "ayuda"])));
        assert!(!pide_ayuda(&v(&[])));
    }
}
