//! `relay avisos pasar` (RUST-32): drain the notice outbox, expire obligations.
//!
//! Until the engine (F5) exists, the Python sweep calls this once per pass.
//! Delivery is idempotent: running the pass N times still leaves exactly one
//! message per (order, event, recipient), and a due obligation escalates once.

use relay_avisos::{drenar, epoch_of};
use relay_core::entorno::{Reloj, Sistema};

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
            return std::path::PathBuf::from(&args[i + 1]);
        }
        i += 1;
    }
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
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
    match drenar::pasar(&base, &root, ahora, &efectos) {
        Ok(reporte) => {
            for linea in &reporte.lineas {
                println!("{linea}");
            }
            0
        }
        Err(e) => fail(&e.to_string()),
    }
}
