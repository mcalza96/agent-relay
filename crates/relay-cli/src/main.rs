//! Binario `relay` (RUST-00): enrutador a Python de lo no migrado.
//!
//! `relay --help` lista los subcomandos de hoy. `relay <cmd> [...]` enruta a
//! `scripts/cli/relay.py` con el argv intacto. Ver [`enrutador`].
#![forbid(unsafe_code)]

use anyhow::Context;
use clap::{Arg, ArgAction, Command};

#[path = "cmd/config.rs"]
mod config;
mod enrutador;

fn cli() -> Command {
    let mut toplevel = Command::new("relay")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Entrada única: lo migrado en nativo, el resto se enruta a Python")
        .arg_required_else_help(true);
    for nombre in enrutador::COMANDOS.iter().chain(enrutador::PROPIOS) {
        toplevel = toplevel.subcommand(
            Command::new(*nombre)
                .about(format!("enruta a Python (sin migrar): scripts/{nombre}.py"))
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

fn resto(cotejo: &clap::ArgMatches, subcomando: &str) -> Vec<String> {
    cotejo
        .subcommand_matches(subcomando)
        .and_then(|m| m.get_many::<String>("resto"))
        .map(|v| v.cloned().collect())
        .unwrap_or_default()
}

fn main() {
    let cotejo = match cli().try_get_matches_from(std::env::args()) {
        Ok(m) => m,
        Err(e) => e.exit(),
    };
    let Some((subcomando, _)) = cotejo.subcommand() else {
        eprintln!("relay: falta subcomando (ver `relay --help`)");
        std::process::exit(2);
    };
    if enrutador::es_migrado(subcomando) {
        eprintln!("relay: {subcomando} figura como migrado pero no tiene nativo");
        std::process::exit(1);
    }
    // RUST-12: `config mostrar` es nativo; el resto de `config` (migrar y
    // demás) sigue en Python hasta su ticket.
    if subcomando == "config" {
        let args = resto(&cotejo, subcomando);
        if args.first().is_some_and(|a| a == "mostrar") {
            std::process::exit(config::mostrar(&args[1..]));
        }
    }
    let args = resto(&cotejo, subcomando);
    let mut cmd = enrutador::comando(subcomando, &args)
        .with_context(|| format!("no encontré scripts/cli/relay.py desde {subcomando}"))
        .unwrap_or_else(|e| {
            eprintln!("relay: {e:?}");
            std::process::exit(1);
        });
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        eprintln!("relay: no pude enrutar a Python: {e}");
        std::process::exit(1);
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(estado) => std::process::exit(estado.code().unwrap_or(1)),
            Err(e) => {
                eprintln!("relay: no pude enrutar a Python: {e}");
                std::process::exit(1);
            }
        }
    }
}
