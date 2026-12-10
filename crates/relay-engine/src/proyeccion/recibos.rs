//! Launch queue, log records and delivery receipts with their states.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::cola_lanzar::EntradaCola;

use super::tickets::es_sin_entrega;

/// Raw queue entries: `*.json`, `*.json.claim`, `*.json.blocked`, `*.json.discarded`.
///
/// The files stay the enumeration (only they know renames); each entry
/// resolves through its base row when the row tracks the same file
/// (`relay_log::queue`). The single writer keeps both copies identical, so
/// the base read changes nothing while the files live; it wins when they
/// disagree, and it is what R4 keeps when the files go.
pub fn leer_cola(root: &Path) -> Vec<(String, PathBuf, serde_json::Value)> {
    let archivos = leer_cola_archivos(root);
    let Some(base) = crate::recibos_base::abrir(root) else {
        return archivos;
    };
    let Ok(filas) = relay_log::queue(&base) else {
        return archivos;
    };
    let por_nombre: BTreeMap<String, &serde_json::Value> = filas
        .iter()
        .map(|(id, sufijo, datos)| (format!("{id}{sufijo}"), datos))
        .collect();
    archivos
        .into_iter()
        .map(|(nombre, ruta, datos)| match por_nombre.get(&nombre) {
            Some(fila) => (nombre, ruta, (*fila).clone()),
            None => (nombre, ruta, datos),
        })
        .collect()
}

/// The file walk behind [`leer_cola`].
fn leer_cola_archivos(root: &Path) -> Vec<(String, PathBuf, serde_json::Value)> {
    let mut out = Vec::new();
    let dir = root.join(".lanzar");
    let entradas = match std::fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(_) => return out,
    };
    for entrada in entradas.filter_map(|e| e.ok()) {
        let nombre = entrada.file_name().to_string_lossy().into_owned();
        if !nombre.ends_with(".json")
            && !nombre.ends_with(".json.claim")
            && !nombre.ends_with(".json.blocked")
            && !nombre.ends_with(".json.discarded")
        {
            continue;
        }
        let datos: serde_json::Value = match std::fs::read_to_string(entrada.path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
        {
            Some(serde_json::Value::Object(_)) => {
                serde_json::from_str(&std::fs::read_to_string(entrada.path()).unwrap_or_default())
                    .unwrap_or(serde_json::Value::Null)
            }
            _ => continue,
        };
        if !matches!(datos, serde_json::Value::Object(_)) {
            continue;
        }
        out.push((nombre, entrada.path(), datos));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Launch log records (`inbox/.lanzar/log`, one JSON per line).
pub fn leer_registro(root: &Path) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let texto = match std::fs::read_to_string(root.join(".lanzar").join("log")) {
        Ok(t) => t,
        Err(_) => return out,
    };
    for linea in texto.lines() {
        if linea.trim().is_empty() {
            continue;
        }
        if let Ok(serde_json::Value::Object(_)) = serde_json::from_str::<serde_json::Value>(linea) {
            out.push(serde_json::from_str(linea).unwrap_or(serde_json::Value::Null));
        }
    }
    out
}

// RUST-66 (3a/2): the receipt walk lives in relay-request::recibos so the
// request layer (lines, close) reads receipts without the engine.
pub use relay_request::recibos::leer_recibos;
pub(crate) use relay_request::recibos::recibos_con_ruta;

pub(crate) fn recibos_por_ticket(
    recibos: &BTreeMap<String, serde_json::Value>,
) -> BTreeMap<String, &serde_json::Value> {
    let mut por_ticket = BTreeMap::new();
    for (id, datos) in recibos {
        if let Some(ticket) = datos.get("ticket").and_then(|v| v.as_str()) {
            por_ticket.entry(ticket.to_string()).or_insert_with(|| {
                let _ = id;
                datos
            });
        }
    }
    por_ticket
}

/// File-visible motor state of a queue entry (Python's no-port path, exact).
fn estado_de_entrada(
    nombre: &str,
    datos: &serde_json::Value,
    recibos: &BTreeMap<String, serde_json::Value>,
    ids_log: &BTreeSet<String>,
    procesados: &BTreeSet<String>,
) -> String {
    let pid = datos.get("id").and_then(|v| v.as_str()).map_or_else(
        || nombre.split(".json").next().unwrap_or(nombre).to_string(),
        str::to_string,
    );
    let ticket = datos.get("ticket").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(recibo) = recibos.get(&pid) {
        if !(datos.get("session").and_then(|v| v.as_str()).is_some()
            && recibo.get("status").and_then(|v| v.as_str()) == Some("lanzado"))
        {
            return estado_de_recibo(recibo);
        }
    }
    let base = format!("{pid}.json");
    let sufijo = nombre.strip_prefix(&base).unwrap_or("");
    match sufijo {
        "" | ".claim" => {
            if sufijo.is_empty() && ids_log.contains(&pid) {
                return "lanzado".to_string();
            }
            "encolado".to_string()
        }
        ".blocked" => "bloqueado".to_string(),
        ".discarded" => "descartado".to_string(),
        _ => {
            let sit = relay_log::consultas::normalizar(
                datos.get("status").and_then(|v| v.as_str()).unwrap_or(""),
            );
            if ["sin_entrega", "superseded"].contains(&sit) {
                return "descartado".to_string();
            }
            if sit == "closed" {
                return "cerrado".to_string();
            }
            let sid = datos.get("session").and_then(|v| v.as_str()).unwrap_or("");
            if procesados.contains(sid) && !sid.is_empty() {
                return "sin_entrega".to_string();
            }
            let _ = ticket;
            "lanzado".to_string()
        }
    }
}

/// Motor state from a receipt (no harness: `lanzado` stays open, fail-closed).
fn estado_de_recibo(recibo: &serde_json::Value) -> String {
    let sit = relay_log::consultas::normalizar(
        recibo.get("status").and_then(|v| v.as_str()).unwrap_or(""),
    );
    match sit {
        "encolado" | "blocked" | "lanzado" | "en_gate" => return sit.to_string(),
        "closed" => return "cerrado".to_string(),
        "superseded" => return "superseded".to_string(),
        "discarded" => return "descartado".to_string(),
        _ => {}
    }
    if recibo.get("excepcion").is_some() {
        return "excepcion".to_string();
    }
    if recibo.get("merged_at").is_some() {
        return "mergeado".to_string();
    }
    if let Some(pr) = recibo.get("pr").and_then(serde_json::Value::as_u64) {
        let _ = pr;
        if recibo
            .get("firmado")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
        {
            return "firmado".to_string();
        }
        if recibo
            .get("linea_integrada")
            .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| !s.is_empty())))
            .unwrap_or(false)
        {
            return "integrado".to_string();
        }
        return "registrado".to_string();
    }
    "entregado".to_string()
}

/// Sessions the reap already processed (`.aviso-dev`, one id per line).
pub fn devs_procesados(root: &Path) -> BTreeSet<String> {
    match std::fs::read_to_string(root.join(".lanzar").join(".aviso-dev")) {
        Ok(t) => t
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        Err(_) => BTreeSet::new(),
    }
}

/// Queue entries and log records with their resolved states, in scan order.
///
/// `resueltos` (pid → `store.estado_recibo`, resolved by the caller through
/// the single reader) wins for log records: the binary never recomputes
/// liveness from sessions on its own. Without it the file-visible subset
/// below applies (native CLI, fail-closed: no receipt means queued).
pub(crate) fn estados_cola(
    root: &Path,
    cola: &[(String, PathBuf, serde_json::Value)],
    registros: &[serde_json::Value],
    recibos: &BTreeMap<String, serde_json::Value>,
    resueltos: Option<&BTreeMap<String, String>>,
) -> (Vec<EntradaCola>, Vec<EntradaCola>) {
    let ids_log: BTreeSet<String> = registros
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let procesados = devs_procesados(root);
    let mut entradas = Vec::new();
    for (nombre, _, datos) in cola {
        let pid = datos.get("id").and_then(|v| v.as_str()).map_or_else(
            || nombre.split(".json").next().unwrap_or(nombre).to_string(),
            str::to_string,
        );
        let estado = estado_de_entrada(nombre, datos, recibos, &ids_log, &procesados);
        entradas.push(EntradaCola {
            id: pid,
            ticket: datos
                .get("ticket")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            estado,
        });
    }
    let mut regs = Vec::new();
    for e in registros {
        let id = e
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if let Some(resuelto) = resueltos.and_then(|m| m.get(&id)) {
            regs.push(EntradaCola {
                id,
                ticket: e.get("ticket").and_then(|v| v.as_str()).map(str::to_string),
                estado: resuelto.clone(),
            });
            continue;
        }
        let estado = match recibos.get(&id) {
            Some(r) => estado_de_recibo(r),
            // Sin recibo rige el estado del registro (`estado_recibo`, lado
            // file-visible): terminal escrito gana, procesado por el reap es
            // `sin_entrega`, y un registro sin sesión nunca arrancó
            // (M-2933, pedido nonato). Lo demás queda encolado
            // (fail-closed, sin puerto).
            None => {
                let sit = e.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if sit == "closed" {
                    "cerrado".to_string()
                } else if es_sin_entrega(sit) {
                    (if sit == "superseded" {
                        "superseded"
                    } else {
                        "descartado"
                    })
                    .to_string()
                } else {
                    let sesion = e.get("session").and_then(|v| v.as_str()).unwrap_or("");
                    if sesion.is_empty() || procesados.contains(sesion) {
                        "sin_entrega".to_string()
                    } else {
                        "encolado".to_string()
                    }
                }
            }
        };
        regs.push(EntradaCola {
            id,
            ticket: e.get("ticket").and_then(|v| v.as_str()).map(str::to_string),
            estado,
        });
    }
    (entradas, regs)
}

/// Open requests per open line (the `pedidos_vivos_por_linea` union, file side).
pub(crate) fn pedidos_vivos(
    registros: &[serde_json::Value],
    estados: &(Vec<EntradaCola>, Vec<EntradaCola>),
) -> BTreeMap<String, Vec<serde_json::Value>> {
    let por_id: BTreeMap<&str, &str> = estados
        .1
        .iter()
        .map(|e| (e.id.as_str(), e.estado.as_str()))
        .collect();
    let mut por_linea: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for e in registros {
        let linea = e.get("linea").and_then(|v| v.as_str()).unwrap_or("");
        if linea.is_empty() {
            continue;
        }
        let id = e.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let estado = por_id.get(id).copied().unwrap_or("encolado");
        if crate::cola_lanzar::TERMINALES.contains(&relay_log::consultas::normalizar(estado)) {
            continue;
        }
        if crate::cola_lanzar::abierto(estado, false) {
            por_linea
                .entry(linea.to_string())
                .or_default()
                .push(e.clone());
        }
    }
    por_linea
}

/// Live requests of each line, the rule `lanzables` projects: launch log ×
/// line, terminal states out. `resueltos` (id -> motor state) carries what a
/// harness already observed; without it `lanzado` stays open (fail-closed).
#[must_use]
pub fn vivos_por_linea(
    root: &Path,
    resueltos: Option<&BTreeMap<String, String>>,
) -> BTreeMap<String, Vec<serde_json::Value>> {
    let recibos = leer_recibos(root);
    let cola = leer_cola(root);
    let registros = leer_registro(root);
    let estados = estados_cola(root, &cola, &registros, &recibos, resueltos);
    pedidos_vivos(&registros, &estados)
}

pub(crate) fn es_terminal(estado: &str) -> bool {
    crate::cola_lanzar::TERMINALES.contains(&relay_log::consultas::normalizar(estado))
}

pub(crate) fn estados_registro(estados: &(Vec<EntradaCola>, Vec<EntradaCola>), i: usize) -> &str {
    estados.1.get(i).map_or("encolado", |e| e.estado.as_str())
}

/// First open request for a ticket over queue files then the log.
pub(crate) fn pedido_para_ticket(
    cola: &[(String, PathBuf, serde_json::Value)],
    estados: &(Vec<EntradaCola>, Vec<EntradaCola>),
    ticket: &str,
) -> Option<String> {
    let patrones = [".json", ".json.claim", ".json.blocked"];
    for (nombre, _, datos) in cola {
        if !patrones.iter().any(|p| nombre.ends_with(p)) {
            continue;
        }
        if datos.get("ticket").and_then(|v| v.as_str()) != Some(ticket) {
            continue;
        }
        let pid = datos.get("id").and_then(|v| v.as_str()).map_or_else(
            || nombre.split(".json").next().unwrap_or(nombre).to_string(),
            str::to_string,
        );
        let estado = estados
            .0
            .iter()
            .find(|e| e.id == pid)
            .map_or("encolado", |e| e.estado.as_str());
        if crate::cola_lanzar::abierto(estado, false) {
            return Some(pid);
        }
    }
    crate::cola_lanzar::pedido_abierto(&[], &estados.1, ticket, false)
}

/// Merged PR numbers from closed receipts.
pub(crate) fn prs_mergeadas(recibos: &BTreeMap<String, serde_json::Value>) -> BTreeSet<u64> {
    recibos
        .values()
        .filter(|d| d.get("status").and_then(|v| v.as_str()) == Some("closed"))
        .filter_map(|d| d.get("pr").and_then(serde_json::Value::as_u64))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::estado_de_recibo;

    /// `dev_worktree descartar` writes `discarded`; it must not stay open
    /// (fell through to `entregado` and held the machine quota).
    #[test]
    fn a_discarded_receipt_is_terminal() {
        for sit in ["discarded", "descartado", "dropped"] {
            let r = serde_json::json!({"id": "X", "status": sit});
            assert_eq!(estado_de_recibo(&r), "descartado", "{sit}");
        }
        let r = serde_json::json!({"id": "X", "status": "delivered"});
        assert_eq!(estado_de_recibo(&r), "entregado");
    }
}
