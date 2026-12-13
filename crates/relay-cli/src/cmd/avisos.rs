//! `relay avisos pasar` (RUST-32): drain the notice outbox, run the pass.
//!
//! Until the engine (F5) exists, the Python sweep calls this once per pass.
//! Delivery is idempotent: running the pass N times still leaves exactly one
//! message per (order, event, recipient).

use relay_avisos::drenar;
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_core::epoch_of;

fn usage() -> i32 {
    eprintln!("usage: relay avisos pasar [--inbox DIR]");
    2
}

fn fail(reason: &str) -> i32 {
    eprintln!("relay avisos: {reason}");
    1
}

fn inbox_root(args: &[String]) -> std::path::PathBuf {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--inbox" && i + 1 < args.len() {
            return relay_core::inbox::resolve_inbox(std::path::Path::new(&args[i + 1]));
        }
        i += 1;
    }
    // Same precedence as the sibling commands: explicit flag, then the
    // environment, then the working directory; a gestion root resolves down
    // to its inbox.
    let raw = Sistema
        .var("RELAY_INBOX")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
        });
    relay_core::inbox::resolve_inbox(&raw)
}

/// Runs `avisos pasar`; prints one line per delivery plus a summary.
pub fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("pasar") {
        return usage();
    }
    let root = inbox_root(&args[1..]);
    let ruta = relay_log::ruta_db(&root);
    let base = match relay_log::conectar(&ruta) {
        Ok(base) => base,
        Err(e) => return fail(&format!("no database at {} ({e})", ruta.display())),
    };
    let ahora = epoch_of(Sistema.ahora().as_str());
    let Some(ahora) = ahora else {
        return fail("the clock returned an unreadable instant");
    };
    // Same effects as the daemon: role mailboxes by registry, statuses to the forge.
    let efectos = relay_engine::efectos_motor::EfectosMotor { raiz: &root };
    // OBLIGACION-DEV-TERMINADO: the finished-dev predicate lives in the
    // engine (launch log, sessions, receipts); the drain just applies it.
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
            for linea in relay_engine::trabados_pase::pasar_si_toca(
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
        Err(e) => fail(&e.to_string()),
    }
}
