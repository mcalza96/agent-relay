//! `relay presupuesto <gestion> [--dias N] [--ahora RFC3339] [--json]`.
//!
//! Tokens per dev intento (p50/p95 delivered vs fallen) and per mailbox per day,
//! read from the harness stores. Read-only: it writes nothing.
#![forbid(unsafe_code)]

use relay_core::entorno::{Reloj, Sistema};
use relay_git::GitCli;
use relay_harness::sesion::Opencode;
use relay_observe::metricas::fuentes::Fuentes;
use relay_observe::metricas::{despliegue, fecha::Ts, presupuesto, Gh, Releases, Ventana};
use std::path::Path;

/// No network: the budget never reads releases.
struct SinGh;

impl Gh for SinGh {
    fn releases(&self, _project: Option<&Path>) -> Releases {
        Releases::default()
    }
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let Some(gestion) = crate::args::posicional(args, &["--dias", "--ahora"]) else {
        return crate::salida::uso(
            "uso: relay presupuesto <gestion> [--dias N] [--ahora RFC3339] [--json]",
        );
    };
    let Some(gestion) = relay_core::fs::canonical(Path::new(&gestion))
        .ok()
        .filter(|p| p.is_dir())
    else {
        eprintln!("presupuesto: no existe la gestión {gestion}");
        return 2;
    };
    let dias = match crate::args::tomar_o_igual(args, "--dias") {
        None => 7,
        Some(t) => match t.parse::<i64>() {
            Ok(d) if d > 0 => d,
            _ => {
                eprintln!("presupuesto: --dias debe ser positivo");
                return 2;
            }
        },
    };
    let ahora = match crate::args::tomar_o_igual(args, "--ahora") {
        Some(t) => Ts::parse(&t),
        None => Ts::parse(Sistema.ahora().as_str()),
    };
    let Some(ahora) = ahora else {
        eprintln!("presupuesto: --ahora no es una fecha");
        return 2;
    };
    let ventana = Ventana::nueva(dias, ahora);
    let fuentes = Fuentes::reunir(&gestion, None, &ventana, &GitCli, &SinGh);
    let puerto = crate::metricas::PuertoTokens {
        tienda: Opencode::del_entorno(&Sistema),
    };
    let lector = despliegue::LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let registro = despliegue::session_registry(&gestion, &despliegue::po_mailbox(&gestion));
    let informe = presupuesto::calcular(
        &fuentes.typed_events,
        &fuentes.sesiones_harness,
        &registro,
        &lector,
        &ventana,
    );
    if args.iter().any(|a| a == "--json") {
        println!("{}", informe.json());
    } else {
        print!("{}", informe.render(&ventana));
    }
    0
}
