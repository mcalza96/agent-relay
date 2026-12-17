//! `relay status <sub> RAIZ ...`: board writers/readers over STATUS rows.
//!
//! Writes are atomic per row ([`relay_board::escribir`]) and never commit
//! the gestion; the caller commits. `sin-retroceso` derives once with this
//! binary, so without two code trees the verdict is `ok` over the compared
//! tickets. `PR closed` needs the forge and stays `false` here: receipts
//! and `origin/main` decide. The clock stamps come from `sellos`
//! (`RELAY_AHORA` in tests, else the system clock).

use std::path::Path;

use relay_board::{filas, reunir};
pub(crate) use relay_engine::tablero::{
    cargar_decisiones, diferencias, refrescar_ticket, sellos, tablero_de, ticket_de,
};

pub(crate) fn uso() -> i32 {
    eprintln!(
        "uso: relay status <marcar|reactivar|alta|depende|reasignar|revisar|migrar|sincronizar|sin-retroceso> RAIZ ..."
    );
    2
}

pub(crate) fn cmd_revisar(gestion: &Path) -> i32 {
    let flags = filas::revisar(gestion);
    if flags.is_empty() {
        println!("ok");
        return 0;
    }
    for f in flags {
        println!("FLAG {f}");
    }
    1
}

pub(crate) fn cmd_migrar(gestion: &Path) -> i32 {
    let tablero = tablero_de(gestion);
    let diff = diferencias(gestion, &tablero);
    if diff.is_empty() {
        println!("ok");
        return 0;
    }
    for (ruta, ticket, celdas, derivado, motivo) in diff {
        println!(
            "{}",
            reunir::linea_migrar(&ruta, &ticket, &celdas, &derivado, &motivo)
        );
    }
    0
}

/// `0` on success, `1` on flagged rows, `2` on misuse.
pub fn run(args: &[String]) -> i32 {
    let Some(sub) = args.first().map(String::as_str) else {
        return uso();
    };
    if args.iter().skip(1).any(|a| a == "--help" || a == "-h") {
        return uso();
    }
    // Args past `sub RAIZ`, empty when absent: each writer prints its own usage.
    let resto = |desde: usize| args.get(desde..).unwrap_or(&[]);
    match sub {
        "revisar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            cmd_revisar(&relay_config::gestion_raiz(Path::new(raiz)))
        }
        "migrar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            cmd_migrar(&relay_config::gestion_raiz(Path::new(raiz)))
        }
        "sincronizar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_sincronizar(&relay_config::gestion_raiz(Path::new(raiz)))
        }
        "marcar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_marcar(
                &relay_config::gestion_raiz(Path::new(raiz)),
                resto(2),
            )
        }
        "reactivar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_reactivar(
                &relay_config::gestion_raiz(Path::new(raiz)),
                resto(2),
            )
        }
        "alta" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            let mut resto = Vec::new();
            if let Some(t) = args.get(2) {
                resto.push(t.clone());
            }
            resto.extend(args.get(3..).unwrap_or(&[]).to_vec());
            crate::status_escrituras::cmd_alta(&relay_config::gestion_raiz(Path::new(raiz)), &resto)
        }
        "depende" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_depende(
                &relay_config::gestion_raiz(Path::new(raiz)),
                resto(2),
            )
        }
        "reasignar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_reasignar(
                &relay_config::gestion_raiz(Path::new(raiz)),
                resto(2),
            )
        }
        "sin-retroceso" => crate::status_escrituras::cmd_sin_retroceso(args),
        _ => uso(),
    }
}
