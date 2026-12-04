//! `relay` binary (RUST-00): router to Python for what is not migrated.
//!
//! `relay --help` lists the commands of today; `relay <cmd> [...]` routes to
//! `scripts/cli/relay.py` with the argv intact. See [`enrutador`].
//!
//! RUST-IDIOMA: the native surface is English. The Spanish commands below are
//! read-only aliases: they resolve to the same native command and warn on
//! stderr. They are removed in RUST-94.
#![forbid(unsafe_code)]

use anyhow::Context;
use clap::{Arg, ArgAction, Command};

#[path = "cmd/config.rs"]
mod config;
#[path = "cmd/inbox.rs"]
mod inbox;
mod enrutador;
#[path = "cmd/log.rs"]
mod log;
#[path = "cmd/payload.rs"]
mod payload;
#[path = "cmd/request.rs"]
mod request;
#[path = "cmd/verify.rs"]
mod verify;

/// Legacy Spanish top-level command -> English native command.
const ALIAS_TOP: &[(&str, &str)] = &[("pedido", "request")];
/// Legacy Spanish `request` subcommands -> English native subcommands.
const ALIAS_REQUEST: &[(&str, &str)] = &[("transicionar", "transition"), ("ver", "show")];
/// Legacy Spanish `log` subcommands -> English native subcommands.
const ALIAS_LOG: &[(&str, &str)] = &[("importar", "import"), ("verificar", "verify")];
/// Legacy Spanish `config` subcommand -> English native subcommand.
const ALIAS_CONFIG: &[(&str, &str)] = &[("mostrar", "show")];

fn cli() -> Command {
    let mut toplevel = Command::new("relay")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Single entry point: native where migrated, routed to Python otherwise")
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
            .about("request state (native, RUST-20): transition | show")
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
        Command::new("pedido")
            .about("deprecated alias of 'request' (read-only)")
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
    // RUST-30: `inbox` ya tiene rama nativa; no se registra dos veces.
    for name in enrutador::COMANDOS
        .iter()
        .chain(enrutador::PROPIOS)
        .filter(|&&name| name != "inbox")
    {
        toplevel = toplevel.subcommand(
            Command::new(*name)
                .about(format!(
                    "routes to Python (not migrated): scripts/{name}.py"
                ))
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

fn deprecation_notice(legacy: &str, canonical: &str) {
    eprintln!("relay: '{legacy}' is deprecated; use '{canonical}'");
}

/// Resolves a legacy alias in place, warning once on stderr.
fn resolve_alias(args: &mut [String], table: &[(&str, &str)]) {
    let Some(first) = args.first() else {
        return;
    };
    if let Some((_, canonical)) = table.iter().find(|(old, _)| *old == first.as_str()) {
        deprecation_notice(first.as_str(), canonical);
        args[0] = (*canonical).to_string();
    }
}

fn canonical_top(subcommand: &str) -> &str {
    match ALIAS_TOP.iter().find(|(old, _)| *old == subcommand) {
        Some((_, canonical)) => {
            deprecation_notice(subcommand, canonical);
            canonical
        }
        None => subcommand,
    }
}

fn main() {
    let matches = match cli().try_get_matches_from(std::env::args()) {
        Ok(m) => m,
        Err(e) => e.exit(),
    };
    let Some((subcommand, _)) = matches.subcommand() else {
        eprintln!("relay: missing subcommand (see `relay --help`)");
        std::process::exit(2);
    };
    let canonical = canonical_top(subcommand);
    if enrutador::es_migrado(canonical) {
        eprintln!("relay: {canonical} is marked as migrated but has no native command");
        std::process::exit(1);
    }

    match canonical {
        // RUST-21: `log import [--seco]` is native; any other `log ...` is misuse.
        "log" => {
            let mut args = remaining(&matches, subcommand);
            resolve_alias(&mut args, ALIAS_LOG);
            std::process::exit(log::run(&args));
        }
        // RUST-20: `request transition|show` is native.
        "request" => {
            let mut args = remaining(&matches, subcommand);
            resolve_alias(&mut args, ALIAS_REQUEST);
            // RUST-22: `--payload-json` enables bridge mode (same signature).
            if args.iter().any(|a| a == "--payload-json") {
                std::process::exit(payload::transicionar(&args));
            }
            match args.first().map(String::as_str) {
                Some("transition") => std::process::exit(request::transition(&args[1..])),
                Some("show") => std::process::exit(request::show(&args[1..])),
                _ => {
                    eprintln!("usage: relay request <transition|show> ...");
                    std::process::exit(2);
                }
            }
        }
        // RUST-12: `config show` is native; the rest of `config` stays in
        // Python until its ticket.
        "config" => {
            let mut args = remaining(&matches, subcommand);
            resolve_alias(&mut args, ALIAS_CONFIG);
            if args.first().is_some_and(|a| a == "show") {
                std::process::exit(config::mostrar(&args[1..]));
            }
        }
        // RUST-30: `inbox send|leer|ack|check` es nativo y es el único escritor
        // de `inbox/*.md`. El modo `--payload-json` atiende a los puentes Python.
        "inbox" => {
            std::process::exit(inbox::ejecutar(&remaining(&matches, subcommand)));
        }
        _ => {}
    }

    let args = remaining(&matches, subcommand);
    let mut cmd = enrutador::comando(subcommand, &args)
        .with_context(|| format!("could not find scripts/cli/relay.py from {subcommand}"))
        .unwrap_or_else(|e| {
            eprintln!("relay: {e:?}");
            std::process::exit(1);
        });
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        eprintln!("relay: could not route to Python: {e}");
        std::process::exit(1);
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(status) => std::process::exit(status.code().unwrap_or(1)),
            Err(e) => {
                eprintln!("relay: could not route to Python: {e}");
                std::process::exit(1);
            }
        }
    }
}
