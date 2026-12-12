//! Remaining archive legs (RUST-70-STATUS): records, log, durations.
//!
//! Moves what `archive.archive` moves after the board legs: old `append`
//! records and `.wakes.log` to monthly files (`podar_registros`), old
//! terminal lines of the launch log with a verified backup (`lanzar_log`)
//! and the durations window beyond `VENTANA_TEST` (discarded, owner
//! decision). The receipt prune (`_poda_recibos`) was cut in
//! FUENTE-UNICA-R4 with the projector write cut. Nothing is committed;
//! `--dry-run` lists without writing.

use std::path::Path;

use relay_board::archivar as a;

/// Append lines never deduplicating (`append_new` with `dedup=False`).
pub(crate) fn anexar(destino: &Path, filas: &[String]) {
    if filas.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(destino.parent().unwrap_or_else(|| Path::new(".")));
    let mut salida = std::fs::read_to_string(destino).unwrap_or_default();
    if !salida.is_empty() && !salida.ends_with('\n') {
        salida.push('\n');
    }
    salida.push_str(&filas.join("\n"));
    salida.push('\n');
    let _ = std::fs::write(destino, salida);
}

/// Prune old `append` records and `.wakes.log` by stamp (`podar_registros`).
pub fn podar_registros(gestion: &Path, ahora: f64, seco: bool) -> Vec<String> {
    let limite = ahora - a::RETENCION_DIAS * 86400.0;
    let mut hechos = Vec::new();
    for (nombre, rel, campo) in a::REGISTROS {
        let vivo = gestion.join(rel);
        let Ok(crudo) = std::fs::read_to_string(&vivo) else {
            continue;
        };
        let lineas: Vec<String> = crudo.lines().map(str::to_string).collect();
        let (quedan, por_mes) = a::viejas_por_mes(&lineas, nombre, campo, limite, ahora);
        if por_mes.is_empty() {
            continue;
        }
        let mut escritas = 0;
        for (mes, filas) in &por_mes {
            escritas += filas.len();
            if !seco {
                anexar(&a::ruta_archivo(&vivo, nombre, mes), filas);
            }
        }
        if !seco {
            let mut salida = quedan.join("\n");
            if !quedan.is_empty() {
                salida.push('\n');
            }
            let _ = std::fs::write(&vivo, salida);
        }
        let rotulo = if nombre == "wakes" {
            ".wakes.log"
        } else {
            nombre
        };
        let destino = if nombre == "wakes" {
            "inbox/archivo/"
        } else {
            "archivo/"
        };
        hechos.push(format!("{rotulo}: {escritas} líneas a {destino}"));
    }
    hechos
}

pub(crate) fn id_de(linea: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(linea)
        .ok()
        .and_then(|v| v.get("id").and_then(|i| i.as_str()).map(str::to_string))
}
