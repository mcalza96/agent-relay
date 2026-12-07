//! `relay dev_worktree cerrar <root> --linea X --integrado SHA [--sincronizar]
//! [--pr-head H]`: close what a line PR integrated and retire the branch when
//! its tip is on main (RUST-66 tramo 3c). Native replacement of
//! `worktree.lines.close_line` and `_retirar_linea`: the checks and the
//! decision live in `relay_request::lineas_cierre`, each request closes through
//! the native per-request close, and the retire in `lineas_retiro`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::dev_worktree_integrar::{harness_propio, lector};
use relay_engine::cierre_main::sincronizar;
use relay_engine::proyeccion::recibos::{devs_procesados, leer_registro, vivos_por_linea};
use relay_git::arbol::GitCli;
use relay_harness::sesion::Estado;
use relay_request::lineas_cierre::{decidir_cierre, verificar_integrada};
use relay_request::lineas_descarte::candado_lanzar;
use relay_request::lineas_retiro::retirar_linea;
use relay_request::recibos::leer_recibos;
use serde_json::{json, Value};

fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Requests of the line launched with a session the files cannot settle
/// (no receipt, or a `lanzado` one) whose session the harness sees gone:
/// they are `sin_entrega`, as Python's `estado_recibo` decided through the
/// port. A session the harness cannot observe stays open (fail-closed).
fn muertos_del_harness(root: &Path, nombre: &str, project: &Path) -> BTreeMap<String, String> {
    let recibos = leer_recibos(root);
    let procesados = devs_procesados(root);
    let propio = harness_propio(project);
    let mut muertos = BTreeMap::new();
    for e in leer_registro(root) {
        let (id, sesion) = (texto(&e, "id"), texto(&e, "session"));
        if texto(&e, "linea") != nombre || id.is_empty() || sesion.is_empty() {
            continue;
        }
        let sin_recibo = recibos
            .get(id)
            .is_none_or(|r| texto(r, "status") == "lanzado");
        if !sin_recibo || procesados.contains(sesion) {
            continue;
        }
        let harness = match texto(&e, "harness") {
            "" => propio.as_str(),
            h => h,
        };
        if matches!(lector(harness).estado(sesion), Ok(Estado::Muerta)) {
            muertos.insert(id.to_string(), "sin_entrega".to_string());
        }
    }
    muertos
}

fn escribir(ruta: &Path, datos: &Value) -> Result<(), String> {
    let mut tmp = ruta.as_os_str().to_owned();
    tmp.push(".tmp");
    let texto = serde_json::to_string(datos).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, texto).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, ruta).map_err(|e| e.to_string())
}

/// Closes line `nombre` at the integrated `integrado`. Returns the line record
/// (retired, or kept open with `cerrados`/`sin_integrar`/`vivos`).
pub fn cerrar_linea(
    root: &Path,
    nombre: &str,
    integrado: &str,
    sincroniza: bool,
    pr_head: Option<&str>,
) -> Result<Value, String> {
    let ruta = relay_request::lineas::ruta(root, nombre)?;
    if !ruta.is_file() {
        return Err(format!("la línea {nombre} no existe"));
    }
    let previo = verificar_integrada(root, nombre, integrado, pr_head)?;
    let sha = texto(&previo, "sha").to_string();
    let head = previo
        .get("head")
        .and_then(Value::as_str)
        .map(str::to_string);
    let prh = previo
        .get("pr_head")
        .and_then(Value::as_str)
        .map(str::to_string);
    let ln = relay_request::lineas::leer(root, nombre)?;
    let project = PathBuf::from(texto(&ln, "project"));
    let aviso = if sincroniza {
        sincronizar(&GitCli, &project)?
    } else {
        None
    };
    let vivos = if prh.is_some() {
        let muertos = muertos_del_harness(root, nombre, &project);
        vivos_por_linea(root, Some(&muertos))
            .remove(nombre)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let plan = decidir_cierre(root, nombre, &sha, head.as_deref(), prh.as_deref(), &vivos)?;
    let lista = |k: &str| plan.get(k).cloned().unwrap_or_else(|| json!([]));
    let mut cerrados = Vec::new();
    for pid in plan
        .get("cerrar")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let hecho = crate::dev_worktree_cerrar::cerrar(root, pid, &sha, false)?;
        cerrados.push(hecho.get("id").cloned().unwrap_or_else(|| json!(pid)));
    }
    let (quedan, vivos_tras) = (lista("quedan"), lista("vivos"));
    let _candado = candado_lanzar(root)?;
    let mut hecho = if plan.get("sin_retiro").and_then(Value::as_bool) == Some(true) {
        // Decision «A»: with live requests or the tip off main nothing retires.
        let mut actual = relay_request::lineas::leer(root, nombre)?;
        if let Some(m) = actual.as_object_mut() {
            m.insert("cerrados".into(), json!(cerrados));
            m.insert("sin_integrar".into(), quedan);
            m.insert("vivos".into(), vivos_tras);
        }
        escribir(&ruta, &actual)?;
        actual
    } else {
        let estado = json!({"closed": sha, "cerrados": cerrados, "sin_integrar": quedan});
        let actual = relay_request::lineas::leer(root, nombre)?;
        retirar_linea(root, &actual, &estado, false, head.as_deref())?
    };
    if let (Some(a), Some(m)) = (aviso, hecho.as_object_mut()) {
        m.insert("sin-sincronizar".into(), json!(a));
    }
    Ok(hecho)
}
