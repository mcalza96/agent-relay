//! One pass of EVENTOS-TRABADOS: stuck tickets become `[encargo]` obligations.
//!
//! Reads the launch query (`relay lanzables`) and the blocked launches, opens
//! an obligation per stuck ticket its PM can act on, and closes the ones whose
//! condition went away. Runs beside `drenar::pasar`, in the daemon and in
//! `relay avisos pasar`; the T1e pass then reminds and escalates them.

#![forbid(unsafe_code)]

use std::path::Path;

use rusqlite::Connection;
use serde_json::{json, Value};

use relay_avisos::drenar::Ejecutor;
use relay_avisos::trabados::{abrir, bloqueados, de_lanzables, resolver, Fila};

/// Launch rows of the gestion holding `raiz`, or `None` when the query fails
/// (then nothing is opened or closed this pass).
fn filas(raiz: &Path, casa: Option<&Path>, ahora: i64) -> Option<Vec<Fila>> {
    let gestion = raiz.parent()?;
    let mut carga = json!({
        "op": "plan.lanzables",
        "gestion": gestion.to_string_lossy(),
        "memo_dir": std::env::temp_dir().join("agent-relay-demanda-memo").to_string_lossy(),
        "ahora_epoch": ahora as f64,
    });
    if let Some(casa) = casa {
        carga["casa"] = casa.to_string_lossy().into();
    }
    let respuesta = crate::puente_plan::plan_lanzables(&carga).ok()?;
    let filas = respuesta.get("filas")?.as_array()?;
    Some(
        filas
            .iter()
            .filter_map(|f| {
                let texto = |k: &str| f.get(k).and_then(Value::as_str).map(str::to_string);
                Some(Fila {
                    ticket: texto("ticket")?,
                    pm: texto("pm"),
                    motivo: texto("motivo"),
                })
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
        .unwrap_or_else(|| "claude".to_string());
    let Some(filas) = filas(raiz, casa, ahora) else {
        return vec!["trabados: lanzables no respondió; sin cambios".to_string()];
    };
    let mut vigentes = de_lanzables(&filas, &tecnica);
    match bloqueados(base, &tecnica) {
        Ok(b) => vigentes.extend(b),
        Err(e) => return vec![format!("trabados: {e}")],
    }
    let mut lineas = Vec::new();
    match resolver(base, &vigentes, cuando) {
        Ok(l) => lineas.extend(l),
        Err(e) => lineas.push(format!("trabados: {e}")),
    }
    match abrir(base, raiz, &vigentes, &tecnica, ahora, cuando) {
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
