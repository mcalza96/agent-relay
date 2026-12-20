//! `relay avisos pasar`: drain the notice outbox, run the pass.
//!
//! The sweep calls this once per pass. Delivery is idempotent: running
//! the pass N times still leaves exactly one message per (order, event,
//! recipient).

use relay_avisos::drenar;
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_core::epoch_of;

const USO: &str = "usage: relay avisos pasar [--inbox DIR]";

fn inbox_root(args: &[String]) -> Result<std::path::PathBuf, String> {
    // Same precedence as the sibling commands: explicit flag, then the
    // environment, then the working directory; a gestion root resolves down
    // to its inbox. An explicit `--inbox` goes through the single
    // chokepoint, so a flag or an id answers the exact usage (exit 2)
    // instead of creating a directory under it.
    if let Some(raw) = crate::args::tomar(args, "--inbox") {
        return relay_core::inbox::require_inbox_arg(Some(&raw), USO);
    }
    let raw = Sistema
        .var("RELAY_INBOX")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
        });
    Ok(relay_core::inbox::resolve_inbox(&raw))
}

/// Runs `avisos pasar`; prints one line per delivery plus a summary.
pub fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("pasar") {
        return crate::salida::uso(USO);
    }
    let root = match inbox_root(&args[1..]) {
        Ok(resuelto) => resuelto,
        Err(texto) => {
            eprintln!("{texto}");
            return 2;
        }
    };
    let ruta = relay_log::ruta_db(&root);
    let base = match relay_log::conectar(&ruta) {
        Ok(base) => base,
        Err(e) => {
            return crate::salida::falla(
                "relay avisos",
                &format!("no database at {} ({e})", ruta.display()),
            );
        }
    };
    let ahora = epoch_of(Sistema.ahora().as_str());
    let Some(ahora) = ahora else {
        return crate::salida::falla("relay avisos", "the clock returned an unreadable instant");
    };
    // Same effects as the daemon: role mailboxes by registry, statuses to the forge.
    let efectos = relay_engine::efectos_motor::EfectosMotor::new(&root);
    // The finished-dev predicate lives in the engine (launch log,
    // sessions, receipts); the drain just applies it.
    let terminado = |de: &str| relay_engine::destinatario_envio::dev_terminado(&root, de);
    match drenar::pasar(&base, &root, ahora, &efectos, &terminado) {
        Ok(reporte) => {
            for linea in &reporte.lineas {
                println!("{linea}");
            }
            // EVENTOS-TRABADOS: stuck tickets become obligations.
            let casa = relay_core::entorno::agent_relay_dir()
                .unwrap_or_else(|| std::path::PathBuf::from(".agent-relay"));
            let cuando = relay_core::fmt_cuando(ahora);
            for linea in relay_engine_lanzador::trabados_pase::pasar_si_toca(
                &base,
                &root,
                Some(&casa),
                ahora,
                &cuando,
                &efectos,
            ) {
                println!("{linea}");
            }
            0
        }
        Err(e) => crate::salida::falla("relay avisos", &e.to_string()),
    }
}
