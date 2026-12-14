//! Measure 8: dev turns (TURNOS-AGRUPADOS).
//!
//! Per-session turns, initial and final context, and calls per turn, read
//! from the harness store through the adapter port (never from the agent).
//! Dev sessions attribute like measure 2: distinct `Arrancado` sessions of
//! the pedidos the merged PRs own. Sessions of a harness without a reader
//! answer `sin dato` naming it, like measure 4.

use super::despliegue::LectorTokens;
use super::fuentes::Fuentes;
use super::{Medida, Ventana, SIN};
use std::collections::{BTreeMap, BTreeSet};

/// Nearest-rank percentile of sorted values, the same rule `p50_p90`
/// applies to hour spans.
fn percentil(mut valores: Vec<f64>, q: f64) -> Option<f64> {
    if valores.is_empty() {
        return None;
    }
    valores.sort_by(f64::total_cmp);
    Some(valores[((q * valores.len() as f64).ceil() as usize).saturating_sub(1)])
}

fn mediana(valores: Vec<f64>) -> Option<f64> {
    percentil(valores, 0.5)
}

/// Turns, initial/final context and calls per turn of the dev sessions
/// behind the merged PRs in the window (measure 8).
pub fn m8_turnos(f: &Fuentes, v: &Ventana, lector: Option<&LectorTokens>) -> Medida {
    let mut prs: BTreeSet<i64> = BTreeSet::new();
    for m in &f.merges {
        if v.dentro(m.ts) {
            prs.insert(m.pr);
        }
    }
    let fuente = "harness store turn detail (dev sessions in the window) + eventos.db (sesiones, Arrancado, PrAbierta)";
    if prs.is_empty() {
        return Medida::nueva(
            "8. Turnos agrupados",
            format!("{SIN}: turnos por sesión (sin merges en la ventana)"),
            fuente,
            "merges de la ventana (n=0)".to_string(),
            v,
        );
    }
    let Some(lector) = lector else {
        return Medida::nueva(
            "8. Turnos agrupados",
            format!("{SIN}: turnos por sesión (sin lector de turnos del harness)"),
            fuente,
            format!("merges de la ventana (n={})", prs.len()),
            v,
        );
    };
    if !f.typed_events_db {
        return Medida::nueva(
            "8. Turnos agrupados",
            format!("{SIN}: turnos por sesión (sin readable inbox/.relay/eventos.db)"),
            "inbox/.relay/eventos.db eventos (Arrancado, PrAbierta)",
            format!("merges de la ventana (n={})", prs.len()),
            v,
        );
    }
    // Dev sessions per PR (same attribution as measure 2).
    let mut sesiones: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for e in &f.typed_events {
        if e.kind != "Arrancado" {
            continue;
        }
        let (Some(pr), Some(sid)) = (f.pr_de_pedido(&e.request), e.sesion.clone()) else {
            continue;
        };
        if prs.contains(&pr) {
            sesiones.entry(pr).or_default().insert(sid);
        }
    }
    // Every session must belong to the reader's harness (same rule as
    // measure 4): another harness without a reader answers `sin dato`.
    let mut ajenos: BTreeSet<String> = BTreeSet::new();
    for sids in sesiones.values() {
        for sid in sids {
            let harness = f.sesiones_harness.get(sid).map_or("", String::as_str);
            if !harness.is_empty() && harness != lector.harness {
                ajenos.insert(harness.to_string());
            }
        }
    }
    if !ajenos.is_empty() {
        let lista: Vec<&String> = ajenos.iter().collect();
        return Medida::nueva(
            "8. Turnos agrupados",
            format!(
                "{SIN}: turnos por sesión (harness sin lectura: {})",
                lista
                    .iter()
                    .map(|h| h.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            fuente,
            format!("merges de la ventana (n={})", prs.len()),
            v,
        );
    }
    let mut turnos: Vec<f64> = Vec::new();
    let mut iniciales: Vec<f64> = Vec::new();
    let mut finales: Vec<f64> = Vec::new();
    let mut por_turno: Vec<f64> = Vec::new();
    let mut leidas = 0usize;
    let mut total_sesiones = 0usize;
    for sids in sesiones.values() {
        for sid in sids {
            total_sesiones += 1;
            let Some(resumen) = lector.puerto.resumen_turnos(sid) else {
                continue;
            };
            leidas += 1;
            if resumen.turnos == 0 {
                continue;
            }
            turnos.push(resumen.turnos as f64);
            if let Some(ctx) = resumen.contexto_inicial {
                iniciales.push(ctx as f64);
            }
            if let Some(ctx) = resumen.contexto_final {
                finales.push(ctx as f64);
            }
            por_turno.push(resumen.llamadas as f64 / resumen.turnos as f64);
        }
    }
    if leidas == 0 || turnos.is_empty() {
        return Medida::nueva(
            "8. Turnos agrupados",
            format!("{SIN}: turnos por sesión (sin lectura en la ventana)"),
            fuente,
            format!(
                "merges de la ventana (n={}); sesiones dev leídas {leidas}/{total_sesiones}",
                prs.len()
            ),
            v,
        );
    }
    let p50 = mediana(turnos.clone()).unwrap_or(0.0);
    let p90 = percentil(turnos, 0.9).unwrap_or(0.0);
    let mut partes = vec![format!("turnos p50 {p50:.0} p90 {p90:.0} (n={})", leidas,)];
    match (mediana(iniciales.clone()), percentil(iniciales, 0.9)) {
        (Some(i50), Some(i90)) => partes.push(format!("ctx inicial p50 {i50:.0} p90 {i90:.0}")),
        _ => partes.push("ctx inicial sin dato (sin contexto registrado)".to_string()),
    }
    match (mediana(finales.clone()), percentil(finales, 0.9)) {
        (Some(f50), Some(f90)) => partes.push(format!("ctx final p50 {f50:.0} p90 {f90:.0}")),
        _ => partes.push("ctx final sin dato (sin contexto registrado)".to_string()),
    }
    match (mediana(por_turno.clone()), percentil(por_turno, 0.9)) {
        (Some(c50), Some(c90)) => partes.push(format!("llamadas/turno p50 {c50:.1} p90 {c90:.1}")),
        _ => partes.push("llamadas/turno sin dato".to_string()),
    }
    Medida::nueva(
        "8. Turnos agrupados",
        partes.join(" · "),
        fuente,
        format!(
            "merges de la ventana (n={}); sesiones dev leídas {leidas}/{total_sesiones}",
            prs.len()
        ),
        v,
    )
}
