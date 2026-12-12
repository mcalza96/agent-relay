//! Single-row plan ops (RUST-52): per-ticket file reads as JSON answers.
//!
//! Pure reads over the gestion: deps, headers, prompts, sessions, diffs and
//! open deliveries. Effects (locks, marks, sends) stay in the Python caller.

#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// Row cells (`""` past the end).
fn celda(celdas: &[String], i: usize) -> &str {
    celdas.get(i).map(String::as_str).unwrap_or("")
}

/// Optional casa registry from a plan payload.
fn casa_de(payload: &Value) -> Option<std::path::PathBuf> {
    payload
        .get("casa")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from)
}

/// `plan.deps_fila`: raw deps of one row (`_deps_fila`); the caller filters.
pub fn plan_deps_fila(payload: &Value) -> Result<Value, String> {
    let celdas: Vec<String> = payload
        .get("celdas")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
    let depende = celda(&celdas, 2);
    Ok(json!({"deps": crate::lanzables::deps_crudos(depende, ticket)}))
}

/// Ticket header reads (`_datos_ticket` family) over the registered repo.
fn datos_de(payload: &Value) -> Result<(Vec<String>, Option<String>, bool), String> {
    let gestion = payload
        .get("gestion")
        .and_then(Value::as_str)
        .ok_or_else(|| "plan: la carga trae {\"gestion\": DIR}".to_string())?;
    let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
    let gestion_p = std::path::Path::new(gestion);
    let casa = casa_de(payload);
    let existe = crate::proyeccion::tickets::ruta_ticket(gestion_p, ticket).is_some();
    let repo = crate::proyeccion::rutas::repo_registrado(gestion_p, casa.as_deref());
    let (archivos, linea) = crate::proyeccion::datos_ticket(gestion_p, &repo, ticket);
    Ok((archivos, linea, existe))
}

/// `plan.datos_ticket`: `(encontrado, Files, **Línea:**)` in one read.
pub fn plan_datos_ticket(payload: &Value) -> Result<Value, String> {
    let (archivos, linea, existe) = datos_de(payload)?;
    Ok(json!({"encontrado": existe, "archivos": archivos, "linea": linea}))
}

/// `plan.archivos`: Files only, for callers without the declared line.
pub fn plan_archivos(payload: &Value) -> Result<Value, String> {
    let (archivos, _, existe) = datos_de(payload)?;
    Ok(json!({"encontrado": existe, "archivos": archivos}))
}

/// `plan.linea`: the declared line; `None` without one.
pub fn plan_linea(payload: &Value) -> Result<Value, String> {
    let (_, linea, _) = datos_de(payload)?;
    Ok(json!({"linea": linea}))
}

/// `plan.ruta_relativa`: Files and diffs share the repo root (`_ruta_relativa`).
pub fn plan_ruta_relativa(payload: &Value) -> Result<Value, String> {
    let gestion = payload.get("gestion").and_then(Value::as_str).unwrap_or("");
    let ruta = payload.get("ruta").and_then(Value::as_str).unwrap_or("");
    let repo = match payload.get("repo").and_then(Value::as_str) {
        Some(r) => std::path::PathBuf::from(r),
        None => crate::proyeccion::rutas::repo_registrado(
            std::path::Path::new(gestion),
            casa_de(payload).as_deref(),
        ),
    };
    Ok(json!({"ruta": crate::proyeccion::ruta_relativa(ruta, &repo)}))
}

/// `plan.prompt_dev`: the ticket's `## Prompt dev` body (`prompt_dev`).
pub fn plan_prompt_dev(payload: &Value) -> Result<Value, String> {
    let gestion = payload
        .get("gestion")
        .and_then(Value::as_str)
        .ok_or_else(|| "plan.prompt_dev: la carga trae {\"gestion\": DIR}".to_string())?;
    let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
    Ok(json!({"prompt": prompt_dev(std::path::Path::new(gestion), ticket)}))
}

/// `## Prompt dev` body with its `TO:`; `None` when unusable.
///
/// Same single read as `_datos_ticket`: the section runs to the next `##`
/// header, blank edges trim, the first line names the recipient and at least
/// one more non-blank line makes it self-contained (prompts.md, regla 5).
pub(crate) fn prompt_dev(gestion: &std::path::Path, ticket: &str) -> Option<String> {
    let ruta = crate::proyeccion::tickets::ruta_ticket(gestion, ticket)?;
    let texto = std::fs::read_to_string(&ruta).ok()?;
    let mut dentro = false;
    let mut cuerpo: Vec<String> = Vec::new();
    for linea in texto.lines() {
        let recortada = linea.trim();
        if es_prompt_dev(recortada) {
            dentro = true;
            continue;
        }
        if dentro && es_seccion(recortada) {
            break;
        }
        if dentro {
            cuerpo.push(linea.to_string());
        }
    }
    while cuerpo.first().is_some_and(|l| l.trim().is_empty()) {
        cuerpo.remove(0);
    }
    while cuerpo.last().is_some_and(|l| l.trim().is_empty()) {
        cuerpo.pop();
    }
    if cuerpo.is_empty() || !es_para(cuerpo[0].trim()) {
        return None;
    }
    if !cuerpo[1..].iter().any(|l| !l.trim().is_empty()) {
        return None;
    }
    let mut salida = cuerpo.join("\n");
    salida.push('\n');
    Some(salida)
}

/// `## Prompt dev` header (`^##\s+Prompt\s+dev\s*$`, case-insensitive).
fn es_prompt_dev(recortada: &str) -> bool {
    let t = match recortada.strip_prefix("##") {
        Some(r) if r.starts_with(char::is_whitespace) => r,
        _ => return false,
    };
    let mut partes = t.split_whitespace();
    partes
        .next()
        .is_some_and(|a| a.eq_ignore_ascii_case("prompt"))
        && partes.next().is_some_and(|b| b.eq_ignore_ascii_case("dev"))
        && partes.next().is_none()
}

/// Any `##` section header (`^##\s+`), which ends the prompt section.
fn es_seccion(recortada: &str) -> bool {
    matches!(recortada.strip_prefix("##"), Some(r) if r.starts_with(char::is_whitespace))
}

/// `TO:` with a recipient (`^TO:\s+\S`, case-insensitive).
fn es_para(primera: &str) -> bool {
    if primera.len() < 3 || !primera[..3].eq_ignore_ascii_case("to:") {
        return false;
    }
    let resto = &primera[3..];
    let recortado = resto.trim_start();
    recortado.len() < resto.len() && !recortado.is_empty()
}

/// `plan.sesion_pm`: whether this PM still needs its session (`exigir`).
///
/// The decision is the binary's (`sesiones` registry); the message stays in
/// Python, which formats it with the existing `turn.cita_para` helper.
pub fn plan_sesion_pm(payload: &Value) -> Result<Value, String> {
    let root = payload
        .get("root")
        .and_then(Value::as_str)
        .ok_or_else(|| "plan.sesion_pm: la carga trae {\"root\": DIR}".to_string())?;
    let pm = payload.get("pm").and_then(Value::as_str).unwrap_or("");
    let texto = match std::fs::read_to_string(std::path::Path::new(root).join(".pm-sessions.json"))
    {
        Ok(t) => t,
        Err(_) => return Ok(json!({"exigir": false})),
    };
    let sesiones: Value =
        serde_json::from_str(&texto).map_err(|e| format!("plan.sesion_pm: sesiones ({e})"))?;
    let registradas = sesiones.as_object().map(|m| m.len()).unwrap_or(0);
    let tiene = sesiones.as_object().is_some_and(|m| m.contains_key(pm));
    Ok(json!({"exigir": registradas > 0 && !tiene}))
}

/// `plan.pm_de_lane`: owning mailbox of a lane cell (`_pm_de_lane`).
pub fn plan_pm_de_lane(payload: &Value) -> Result<Value, String> {
    let lane = payload.get("lane").and_then(Value::as_str).unwrap_or("");
    let pms: Vec<String> = payload
        .get("pms")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({"pm": crate::lanzables::pm_de_lane(lane, &pms)}))
}

/// `plan.diff_linea`: files the line's branch changed (`_diff_linea`).
pub fn plan_diff_linea(payload: &Value) -> Result<Value, String> {
    let linea = payload.get("linea").cloned().unwrap_or(Value::Null);
    let repo = linea.get("project").and_then(Value::as_str).unwrap_or("");
    if repo.is_empty() {
        return Ok(json!({"archivos": Vec::<String>::new()}));
    }
    let rama = linea.get("branch").and_then(Value::as_str).unwrap_or("");
    let diffs = crate::proyeccion::CliDiffs;
    let repo_p = std::path::Path::new(repo);
    let mut archivos = std::collections::BTreeSet::new();
    for nombre in <crate::proyeccion::CliDiffs as crate::proyeccion::Diffs>::nombres(
        &diffs,
        repo,
        &format!("origin/main...{rama}"),
    ) {
        archivos.insert(crate::proyeccion::ruta_relativa(&nombre, repo_p));
    }
    Ok(json!({"archivos": archivos.into_iter().collect::<Vec<_>>()}))
}

/// `plan.diff_pedido`: `base...rama` plus worktree status (`_diff_pedido`).
pub fn plan_diff_pedido(payload: &Value) -> Result<Value, String> {
    let entry = payload.get("entry").cloned().unwrap_or(Value::Null);
    let gestion = payload.get("gestion").and_then(Value::as_str).unwrap_or("");
    let repo = entry
        .get("project")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            crate::proyeccion::rutas::repo_registrado(
                std::path::Path::new(gestion),
                casa_de(payload).as_deref(),
            )
        });
    let gestion_p = std::path::Path::new(gestion);
    let diffs = crate::proyeccion::CliDiffs;
    let mut archivos = std::collections::BTreeSet::new();
    let base = entry.get("base").and_then(Value::as_str).unwrap_or("");
    let rama = entry.get("branch").and_then(Value::as_str).unwrap_or("");
    if !repo.as_os_str().is_empty() && !base.is_empty() && !rama.is_empty() {
        use crate::proyeccion::Diffs;
        let repo_s = repo.to_string_lossy().into_owned();
        let punta = diffs
            .revision(&repo_s, rama)
            .unwrap_or_else(|| rama.to_string());
        for nombre in diffs.nombres(&repo_s, &format!("{base}...{punta}")) {
            archivos.insert(crate::proyeccion::ruta_relativa(&nombre, &repo));
        }
    }
    if let Some(dir) = entry.get("directory").and_then(Value::as_str) {
        use crate::proyeccion::Diffs;
        for nombre in diffs.trabajo(dir) {
            let ruta = if gestion_p.as_os_str().is_empty() {
                crate::proyeccion::ruta_normal(&nombre)
            } else {
                let limpia = crate::proyeccion::ruta_normal(&nombre);
                if std::path::Path::new(&limpia).is_absolute() {
                    crate::proyeccion::ruta_relativa(&limpia, &repo)
                } else {
                    limpia
                }
            };
            archivos.insert(ruta);
        }
    }
    Ok(json!({"archivos": archivos.into_iter().collect::<Vec<_>>()}))
}

/// `plan.entregas_abiertas`: non-final receipts with owner and ticket.
///
/// `(id, path, receipt, pm, ticket)` like `_entregas_abiertas`: the pm and
/// the ticket come from the launch log, falling back to the line owner.
pub fn plan_entregas_abiertas(payload: &Value) -> Result<Value, String> {
    let root = payload
        .get("root")
        .and_then(Value::as_str)
        .ok_or_else(|| "plan.entregas_abiertas: la carga trae {\"root\": DIR}".to_string())?;
    let root_p = std::path::Path::new(root);
    let registros = crate::proyeccion::leer_registro(root_p);
    let por_id: std::collections::BTreeMap<&str, &Value> = registros
        .iter()
        .filter_map(|e| Some((e.get("id")?.as_str()?, e)))
        .collect();
    let lineas = crate::proyeccion::leer_lineas(root_p, &crate::proyeccion::CacheDiffs::default());
    let mut duenas = std::collections::BTreeMap::new();
    for l in lineas.iter().filter(|l| l.activa) {
        if !l.nombre.is_empty() && !l.pm.is_empty() {
            duenas.insert(l.nombre.clone(), l.pm.clone());
        }
    }
    let mut abiertas = Vec::new();
    for (pid, ruta, datos) in crate::proyeccion::recibos::recibos_con_ruta(root_p) {
        if crate::proyeccion::tickets::es_final(
            datos.get("status").and_then(|v| v.as_str()).unwrap_or(""),
        ) {
            continue;
        }
        let clave = datos
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or(pid.as_str());
        let entry = por_id.get(clave).copied().unwrap_or(&Value::Null);
        let pm = entry
            .get("pm")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                datos
                    .get("linea")
                    .and_then(Value::as_str)
                    .and_then(|n| duenas.get(n).cloned())
            });
        let ticket = entry
            .get("ticket")
            .and_then(Value::as_str)
            .map(str::to_string);
        abiertas.push(json!([pid, ruta.to_string_lossy(), datos, pm, ticket,]));
    }
    Ok(json!({"abiertas": abiertas}))
}
