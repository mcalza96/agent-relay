//! One pass of EVENTOS-TRABADOS: stuck tickets become `[encargo]` obligations.
//!
//! Reads the launch query (`relay lanzables`) and the blocked launches and
//! opens a commitment per stuck ticket its PM can act on (one per holder).
//! Runs beside `drenar::pasar`, in the daemon and in `relay avisos pasar`;
//! that pass reminds, escalates and closes them by the ticket's outcome.

#![forbid(unsafe_code)]

use std::path::Path;

use rusqlite::Connection;

use relay_avisos::drenar::Ejecutor;
use relay_avisos::trabados::{abrir, bloqueados, de_lanzables, soltar, Fila};

/// Launch rows of the gestion holding `raiz`, or `None` when the query fails
/// (then nothing is opened or closed this pass).
fn filas(raiz: &Path, casa: Option<&Path>, ahora: i64) -> Option<Vec<Fila>> {
    let gestion = raiz.parent()?;
    let memo = std::env::temp_dir().join("agent-relay-demanda-memo");
    let entrada = crate::proyeccion::Entrada {
        gestion,
        casa,
        ahora_min: None,
        ahora_epoch: Some(ahora as f64),
        memo_dir: &memo,
        estados: None,
    };
    Some(
        crate::proyeccion::lanzables(&entrada)
            .into_iter()
            .map(|f| Fila {
                ticket: f.ticket,
                pm: f.pm,
                motivo: f.motivo,
            })
            .collect(),
    )
}

/// Opens and closes stuck-ticket obligations; one line per change.
pub fn pasar(
    base: &Connection,
    raiz: &Path,
    casa: Option<&Path>,
    ahora: i64,
    cuando: &str,
    ejecutor: &dyn Ejecutor,
) -> Vec<String> {
    let tecnica = ejecutor
        .buzon_de_rol("tecnica")
        .or_else(|| relay_config::buzon_de_rol_en(raiz, "tecnica"))
        .unwrap_or_default();
    let po = ejecutor
        .buzon_de_rol("po")
        .or_else(|| relay_config::buzon_de_rol_en(raiz, "po"))
        .unwrap_or_default();
    let Some(filas) = filas(raiz, casa, ahora) else {
        return vec!["trabados: lanzables no respondió; sin cambios".to_string()];
    };
    let mut vigentes = de_lanzables(&filas, &tecnica);
    match bloqueados(base, &tecnica, &|b| ejecutor.es_buzon_de_rol(b)) {
        Ok(b) => vigentes.extend(b),
        Err(e) => return vec![format!("trabados: {e}")],
    }
    let mut lineas = Vec::new();
    if let Err(e) = soltar(
        base,
        &vigentes,
        ahora,
        ejecutor.compromiso().plazo_secs.max(1),
    ) {
        lineas.push(format!("trabados: {e}"));
    }
    match abrir(base, raiz, &vigentes, &tecnica, cuando, &po) {
        Ok(l) => {
            // A new [encargo] that nobody wakes waits for the next message.
            for buzon in l.iter().filter_map(|x| relay_avisos::trabados::avisado(x)) {
                ejecutor.despertar(buzon);
            }
            lineas.extend(l);
        }
        Err(e) => lineas.push(format!("trabados: {e}")),
    }
    lineas
}

/// Seconds between two passes: `lanzables` costs a few seconds per gestion.
pub const CADA_S: i64 = 300;

/// [`pasar`] when the last one of this inbox ran [`CADA_S`] ago or more; the
/// mark lives beside `eventos.db`. A `trabados.off` file there turns the
/// pass off for that project (owner, 2026-12-08: off for a dormant project).
pub fn pasar_si_toca(
    base: &Connection,
    raiz: &Path,
    casa: Option<&Path>,
    ahora: i64,
    cuando: &str,
    ejecutor: &dyn Ejecutor,
) -> Vec<String> {
    let marca = relay_log::ruta_db(raiz).with_file_name("trabados.ts");
    if marca.with_file_name("trabados.off").exists() {
        return Vec::new();
    }
    let ultima: i64 = std::fs::read_to_string(&marca)
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0);
    if ahora - ultima < CADA_S {
        return Vec::new();
    }
    let _ = std::fs::write(&marca, ahora.to_string());
    pasar(base, raiz, casa, ahora, cuando, ejecutor)
}
