//! Plan bridge ops (RUST-52): `plan.lanzables` and `cola.pedido_abierto`.
//!
//! The gather inputs (gestion, casa, memo dir, clocks) arrive in the payload,
//! resolved by the caller: no env or clock reads in here. A missing memo dir
//! is the empty path (reads fail, demand stays fail-closed `true`).

#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// `plan.lanzables`: native gather (`proyeccion::leer` with `CacheDiffs`: one refs read per repo) and
/// `lanzables::evaluar`, shaped like `board/launchable.py::lanzables`.
///
/// Without `ahora_min` the `hora:` conditions stay pending (fail-closed):
/// whoever knows the clock passes it explicitly; the native CLI computes it.
/// Without `ahora_epoch` the demand memo reads as stale (demand, fail-closed).
pub fn plan_lanzables(payload: &Value) -> Result<Value, String> {
    let (gestion, casa, memo, ahora_min, ahora_epoch) = insumos_de(payload)?;
    let registros_linea = registros_de(payload);
    let estados = estados_de(payload);
    let entrada = crate::proyeccion::Entrada {
        gestion: &gestion,
        casa: casa.as_deref(),
        ahora_min,
        ahora_epoch,
        memo_dir: &memo,
        registros_linea,
        estados,
    };
    let filas = crate::lanzables::evaluar(&crate::proyeccion::leer(
        &entrada,
        &crate::proyeccion::CacheDiffs::default(),
    ));
    Ok(json!({"filas": filas}))
}

/// `cola.pedido_abierto`: id of the first open request for the ticket, like
/// `launch_queue.pedido_abierto`. The queue and the log arrive with their
/// state already resolved; `retry` ignores the non-final receipt, like the
/// motor.
pub fn cola_pedido_abierto(payload: &Value) -> Result<Value, String> {
    let cola: Vec<crate::cola_lanzar::EntradaCola> =
        serde_json::from_value(payload.get("cola").cloned().unwrap_or(Value::Null))
            .map_err(|e| format!("cola.pedido_abierto: cola ({e})"))?;
    let registros: Vec<crate::cola_lanzar::EntradaCola> =
        serde_json::from_value(payload.get("registros").cloned().unwrap_or(Value::Null))
            .map_err(|e| format!("cola.pedido_abierto: registros ({e})"))?;
    let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
    let retry = payload
        .get("retry")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(json!({"id": crate::cola_lanzar::pedido_abierto(&cola, &registros, ticket, retry)}))
}

/// `plan.sin_cupo`: every row before the machine quota (`_evaluar_sin_cupo`).
///
/// Same gather as [`plan_lanzables`]; the demand writer and the panel need
/// the unfiltered list (`any` stops at the first launchable).
pub fn plan_sin_cupo(payload: &Value) -> Result<Value, String> {
    let (gestion, casa, memo, ahora_min, ahora_epoch) = insumos_de(payload)?;
    let registros_linea = registros_de(payload);
    let estados = estados_de(payload);
    let entrada = crate::proyeccion::Entrada {
        gestion: &gestion,
        casa: casa.as_deref(),
        ahora_min,
        ahora_epoch,
        memo_dir: &memo,
        registros_linea,
        estados,
    };
    let filas = crate::lanzables::evaluar_sin_cupo(&crate::proyeccion::leer(
        &entrada,
        &crate::proyeccion::CacheDiffs::default(),
    ));
    Ok(json!({"filas": filas}))
}

/// Shared gather inputs for the plan queries (mirrors [`plan_lanzables`]).
///
/// Paths are owned so each op builds its [`crate::proyeccion::Entrada`] from
/// locals: `(gestion, casa, memo_dir, ahora_min, ahora_epoch)`.
type Insumos = (
    std::path::PathBuf,
    Option<std::path::PathBuf>,
    std::path::PathBuf,
    Option<u32>,
    Option<f64>,
);

fn insumos_de(payload: &Value) -> Result<Insumos, String> {
    let gestion = payload
        .get("gestion")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "plan: la carga trae {\"gestion\": DIR}".to_string())?;
    let casa = payload
        .get("casa")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from);
    let memo = payload
        .get("memo_dir")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let ahora_min = payload
        .get("ahora_min")
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    let ahora_epoch = payload.get("ahora_epoch").and_then(Value::as_f64);
    Ok((gestion, casa, memo, ahora_min, ahora_epoch))
}

/// `registros por línea` resolved by the caller (the bridge reads the key
/// through the single reader); `None` lets the gather read `proyecto.toml`.
fn registros_de(payload: &Value) -> Option<std::collections::BTreeSet<String>> {
    payload
        .get("registros_linea")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
}

/// Request liveness (pid → `store.estado_recibo`) resolved by the caller
/// through the single reader; `None` keeps the file-visible subset.
fn estados_de(payload: &Value) -> Option<std::collections::BTreeMap<String, String>> {
    payload.get("estados").and_then(Value::as_object).map(|m| {
        m.iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
            .collect()
    })
}

/// Row cell `i` (`""` past the end), like `board.status.celda`.
fn celda(celdas: &[String], i: usize) -> &str {
    celdas.get(i).map(String::as_str).unwrap_or("")
}

/// `plan.demanda`: another gestion's sweep demand (`demanda_de_barrido`).
///
/// Fail-closed like Python: missing memo, stale seal or unknown turn means
/// demand. `turno` defaults to the fondo registry (`casa`).
pub fn plan_demanda(payload: &Value) -> Result<Value, String> {
    let gestion = payload
        .get("gestion")
        .and_then(Value::as_str)
        .ok_or_else(|| "plan.demanda: la carga trae {\"gestion\": DIR}".to_string())?;
    let memo = payload
        .get("memo_dir")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let casa = payload
        .get("casa")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from);
    let turno = payload
        .get("turno")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| crate::contexto::turno_actual(casa.as_deref()));
    let ahora = payload.get("ahora").and_then(Value::as_f64);
    Ok(json!({
        "demanda": crate::contexto::demanda_de_barrido(&memo, gestion, turno, ahora),
    }))
}

/// `plan.oportunidades`: ticket map plus closed rows (`oportunidades_datos`).
///
/// `filas` arrive as `[[epic, ticket, celdas]]`; `entry` overrides `lineas`
/// with its own line. Without `root` (or `gestion`) only the row-closed set
/// answers; with it, line-integrated predecessors and archived tickets join.
pub fn plan_oportunidades(payload: &Value) -> Result<Value, String> {
    use std::collections::{BTreeMap, BTreeSet};
    let filas: Vec<(String, String, Vec<String>)> = payload
        .get("filas")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    let b = f.as_array()?;
                    Some((
                        b.first()?.as_str()?.to_string(),
                        b.get(1)?.as_str()?.to_string(),
                        b.get(2)?
                            .as_array()?
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut lineas: Vec<String> = payload
        .get("lineas")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if let Some(l) = payload
        .get("entry")
        .and_then(|e| e.get("linea"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        lineas = vec![l.to_string()];
    }
    let root: Option<std::path::PathBuf> = payload
        .get("root")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from)
        .or_else(|| {
            payload
                .get("gestion")
                .and_then(Value::as_str)
                .map(|g| std::path::Path::new(g).join("inbox"))
        });
    let mut por_ticket: BTreeMap<String, Vec<(String, Vec<String>)>> = BTreeMap::new();
    for (epic, ticket, celdas) in &filas {
        por_ticket
            .entry(ticket.clone())
            .or_default()
            .push((epic.clone(), celdas.clone()));
    }
    let es_cerrada =
        |c: &[String]| crate::proyeccion::estado_escrito(celda(c, 3)).as_deref() == Some("closed");
    let mut cerrados: BTreeSet<String> = por_ticket
        .iter()
        .filter(|(_, cs)| cs.iter().all(|(_, c)| es_cerrada(c)))
        .map(|(t, _)| t.clone())
        .collect();
    if let Some(root) = root {
        let lineas_leidas =
            crate::proyeccion::leer_lineas(&root, &crate::proyeccion::CacheDiffs::default());
        let recibos = crate::proyeccion::leer_recibos(&root);
        for nombre in &lineas {
            let activa = lineas_leidas
                .iter()
                .any(|l| &l.nombre == nombre && l.activa);
            if !activa {
                continue;
            }
            for ticket in por_ticket.keys() {
                let integrado = recibos.values().any(|d| {
                    d.get("linea").and_then(|v| v.as_str()) == Some(nombre.as_str())
                        && d.get("ticket").and_then(|v| v.as_str()) == Some(ticket.as_str())
                        && crate::proyeccion::tickets::linea_integrada(d)
                });
                if integrado {
                    cerrados.insert(ticket.clone());
                }
            }
        }
        // Archived `closed` rows stay closed even without a live row: the
        // gestion comes explicit, or as the parent when `root` is its inbox
        // (the panel calls with `root` only, like the Python it replaced).
        let gestion_archivo: Option<std::path::PathBuf> = payload
            .get("gestion")
            .and_then(Value::as_str)
            .filter(|g| !g.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| {
                (root.file_name().and_then(|n| n.to_str()) == Some("inbox"))
                    .then(|| root.parent().map(|p| p.to_path_buf()))
                    .flatten()
            });
        if let Some(gestion) = gestion_archivo {
            let (archivados, _) = crate::proyeccion::tickets_de_status(&gestion);
            cerrados.extend(
                archivados
                    .into_iter()
                    .filter(|t| !por_ticket.contains_key(t)),
            );
        }
    }
    Ok(json!({
        "por_ticket": por_ticket,
        "cerrados": cerrados.into_iter().collect::<Vec<_>>(),
    }))
}

/// `plan.dependencias`: still-open deps of a ticket (`dependencias_abiertas`).
///
/// Closed means `closed` rows plus archived tickets; without an open or
/// pending row there is nothing to wait for.
pub fn plan_dependencias(payload: &Value) -> Result<Value, String> {
    use std::collections::{BTreeMap, BTreeSet};
    let gestion = payload
        .get("gestion")
        .and_then(Value::as_str)
        .ok_or_else(|| "plan.dependencias: la carga trae {\"gestion\": DIR}".to_string())?;
    let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
    let gestion_p = std::path::Path::new(gestion);
    let mut por_ticket: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for (_, id, celdas) in crate::proyeccion::filas_status(gestion_p) {
        por_ticket.entry(id).or_default().push(celdas);
    }
    let es = |c: &[String], prefs: &[&str]| {
        crate::proyeccion::estado_escrito(celda(c, 3))
            .is_some_and(|e| prefs.iter().any(|p| e == *p))
    };
    let mut cerrados: BTreeSet<String> = por_ticket
        .iter()
        .filter(|(_, cs)| cs.iter().all(|c| es(c, &["closed"])))
        .map(|(t, _)| t.clone())
        .collect();
    let (archivados, _) = crate::proyeccion::tickets_de_status(gestion_p);
    cerrados.extend(
        archivados
            .into_iter()
            .filter(|t| !por_ticket.contains_key(t)),
    );
    let vacias: Vec<Vec<String>> = Vec::new();
    let vivas = por_ticket.get(ticket).unwrap_or(&vacias);
    let Some(primera) = vivas.iter().find(|c| es(c, &["open", "pending"])) else {
        return Ok(json!({"abiertas": Vec::<String>::new()}));
    };
    let depende = celda(primera, 2).to_string();
    let abiertas = crate::lanzables::deps_crudos(&depende, ticket)
        .into_iter()
        .filter(|d| !cerrados.contains(d))
        .collect::<Vec<_>>();
    Ok(json!({"abiertas": abiertas}))
}

/// Dispatches the `plan.*`/`cola.*` surface to its owner module.
///
/// One guarded arm in [`crate::puente::atender`] routes here, so `puente.rs`
/// stays under the file-size rule; unknown ops fail closed like the rest.
pub fn atender_plan(op: &str, payload: &Value) -> Result<Value, String> {
    match op {
        "plan.lanzables" => plan_lanzables(payload),
        "plan.sin_cupo" => plan_sin_cupo(payload),
        "plan.oportunidades" => plan_oportunidades(payload),
        "plan.dependencias" => plan_dependencias(payload),
        "plan.demanda" => plan_demanda(payload),
        "plan.deps_fila" => crate::puente_ficha::plan_deps_fila(payload),
        "plan.datos_ticket" => crate::puente_ficha::plan_datos_ticket(payload),
        "plan.archivos" => crate::puente_ficha::plan_archivos(payload),
        "plan.linea" => crate::puente_ficha::plan_linea(payload),
        "plan.ruta_relativa" => crate::puente_ficha::plan_ruta_relativa(payload),
        "plan.prompt_dev" => crate::puente_ficha::plan_prompt_dev(payload),
        "plan.sesion_pm" => crate::puente_ficha::plan_sesion_pm(payload),
        "plan.pm_de_lane" => crate::puente_ficha::plan_pm_de_lane(payload),
        "plan.diff_linea" => crate::puente_ficha::plan_diff_linea(payload),
        "plan.diff_pedido" => crate::puente_ficha::plan_diff_pedido(payload),
        "plan.entregas_abiertas" => crate::puente_ficha::plan_entregas_abiertas(payload),
        "cola.pedido_abierto" => cola_pedido_abierto(payload),
        _ => Err(format!("motor: op desconocida ({op})")),
    }
}
