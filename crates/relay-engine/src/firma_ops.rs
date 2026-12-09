//! RUST-61: the `request.*` bridge ops of signing (I3).
//!
//! Thin JSON wrappers over [`crate::firmar`]: they read the gathered
//! payload (rows, mailbox roles, same-tree map) and answer the decided
//! JSON. Errors come back as `{"error": "..."}` with the exact Spanish
//! wording, so the bridge raises the same `ValueError` the Python did.
#![forbid(unsafe_code)]

use crate::firmar::{doble_firma, exigir, politica, rol_firmante, sha_valido, Exigir, ROLES};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// The raw `firmas_config` payload: missing/null means the key is absent
/// (the default applies); anything else goes through `politica` untouched,
/// so a non-list or a non-string member fails with the same recipe.
fn configuradas(payload: &Value) -> Option<Vec<String>> {
    match payload.get("firmas_config") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|v| v.as_str().unwrap_or("").to_string())
                .collect(),
        ),
        Some(_) => Some(vec![String::new()]),
    }
}

fn filas_de(valor: Option<&Value>) -> Vec<Map<String, Value>> {
    valor
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|f| f.as_object().cloned()).collect())
        .unwrap_or_default()
}

fn mapa_cadenas(valor: Option<&Value>) -> BTreeMap<String, Vec<String>> {
    valor
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| {
                    let roles = v
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    (k.clone(), roles)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn texto(valor: Option<&Value>) -> Option<String> {
    valor.and_then(Value::as_str).map(str::to_string)
}

/// Project whose config resolves `firmas_config` when the caller stops
/// gathering it (RUST-93B1: the worktree family no longer reads TOML).
fn proyecto_de(carga: &Value) -> Option<String> {
    texto(carga.get("project")).filter(|p| !p.is_empty())
}

/// `firmas_config` from disk: `merge_autoriza` over `project` (absent project
/// keeps the old default). A broken config errors like the Python did.
fn firmas_desde_disco(carga: &Value, ui: bool) -> Result<Option<Vec<String>>, String> {
    let Some(project) = proyecto_de(carga) else {
        return Ok(None);
    };
    let config = crate::ops_worktree::config_vigente(Path::new(&project))?;
    // `merge_autoriza_sin_ui` is not a ProyectoConfig key (RUST-93A denies
    // unknown fields): undeclared, it always falls to the `tecnica` default,
    // exactly like `datos.get(clave)` returning None did.
    let lista: Vec<String> = if ui {
        config.merge_autoriza.clone()
    } else {
        Vec::new()
    };
    Ok(if lista.is_empty() { None } else { Some(lista) })
}

/// Mailbox maps from disk over `root` (then `project`): mailbox per role plus
/// roles per mailbox (what `approvals._sign_payload` gathered from `core.roles`).
pub(crate) type MapasBuzon = (BTreeMap<String, String>, BTreeMap<String, Vec<String>>);

fn buzones_desde_disco(carga: &Value) -> Result<MapasBuzon, String> {
    let base = texto(carga.get("root"))
        .filter(|r| !r.is_empty())
        .or_else(|| proyecto_de(carga))
        .unwrap_or_default();
    let config = crate::ops_worktree::config_vigente(Path::new(&base))?;
    let buzones = crate::ops_worktree::buzones_vigentes(&config);
    let roles = crate::ops_worktree::roles_por_buzon(&buzones);
    Ok((buzones, roles))
}

/// `request.sign`: the full `exigir` decision over gathered rows.
pub fn op_sign(payload: &Value) -> Result<Value, String> {
    let pr = payload
        .get("pr")
        .and_then(Value::as_u64)
        .ok_or_else(|| "request.sign: falta `pr` (número de la PR)".to_string())?;
    let sha = payload
        .get("sha")
        .and_then(Value::as_str)
        .ok_or_else(|| "request.sign: falta `sha` (head exacto)".to_string())?;
    let root = payload.get("root").and_then(Value::as_str).unwrap_or("");
    let registrado = payload.get("registrado").and_then(Value::as_str);
    let ui = payload.get("ui").and_then(Value::as_bool).unwrap_or(true);
    let firmas_config = match configuradas(payload) {
        Some(firmas) => Some(firmas),
        // A broken config answers with its recipe (business refusal as
        // data), like the Python `ValueError` the caller raised with.
        None => match firmas_desde_disco(payload, ui) {
            Ok(firmas) => firmas,
            Err(motivo) => return Ok(json!({"error": motivo})),
        },
    };
    let requeridas = politica(ui, firmas_config.as_deref())?;
    let frenos: Vec<String> = payload
        .get("frenos")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let filas = filas_de(payload.get("filas"));
    let misma_mapa: BTreeMap<String, bool> = payload
        .get("misma")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_bool().unwrap_or(false)))
                .collect()
        })
        .unwrap_or_default();
    let (buzon_mapa, roles_mapa): MapasBuzon =
        match (payload.get("buzon_por_rol"), payload.get("roles_por_buzon")) {
            (Some(_), Some(_)) => (
                payload
                    .get("buzon_por_rol")
                    .and_then(Value::as_object)
                    .map(|m| {
                        m.iter()
                            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                            .collect()
                    })
                    .unwrap_or_default(),
                mapa_cadenas(payload.get("roles_por_buzon")),
            ),
            // The caller stopped gathering mailboxes (RUST-93B1): resolve
            // them from the config governing `root`, or refuse with its recipe.
            _ => match buzones_desde_disco(payload) {
                Ok(maps) => maps,
                Err(motivo) => return Ok(json!({"error": motivo})),
            },
        };
    let sesion_mapa: BTreeMap<String, Option<(String, String)>> = payload
        .get("sesion_por_buzon")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| {
                    let par = v.as_object().and_then(|o| {
                        Some((
                            o.get("harness")?.as_str()?.to_string(),
                            o.get("sesion")?.as_str()?.to_string(),
                        ))
                    });
                    (k.clone(), par)
                })
                .collect()
        })
        .unwrap_or_default();
    let entrada = Exigir {
        pr,
        sha,
        root,
        registrado,
        frenos: &frenos,
        requeridas: &requeridas,
        filas: &filas,
        misma: &|origen| misma_mapa.get(origen).copied().unwrap_or(false),
        buzon_de: &|rol| buzon_mapa.get(rol).cloned().unwrap_or_default(),
        roles_de: &|buzon| roles_mapa.get(buzon).cloned().unwrap_or_default(),
        sesion_de: &|buzon| sesion_mapa.get(buzon).cloned().flatten(),
    };
    match exigir(&entrada) {
        Ok(usadas) => {
            let firmas: Vec<Value> = usadas.into_iter().map(|u| Value::Object(u.fila)).collect();
            Ok(serde_json::json!({"firmas": firmas}))
        }
        Err(motivo) => Ok(serde_json::json!({"error": motivo})),
    }
}

/// `request.approve`: validates the `aprobar` decision (role, identity is
/// checked by the caller, single signature per actor).
pub fn op_approve(payload: &Value) -> Result<Value, String> {
    let pr = payload
        .get("pr")
        .and_then(Value::as_u64)
        .ok_or_else(|| "request.approve: falta `pr` (número de la PR)".to_string())?;
    let sha = payload
        .get("sha")
        .and_then(Value::as_str)
        .ok_or_else(|| "request.approve: falta `sha` (head exacto)".to_string())?;
    if !sha_valido(sha) {
        return Ok(
            serde_json::json!({"error": "--sha debe ser un SHA completo de 40 caracteres hexadecimales"}),
        );
    }
    let ui = payload.get("ui").and_then(Value::as_bool).unwrap_or(true);
    let firmas_config = configuradas(payload);
    let requeridas = match politica(ui, firmas_config.as_deref()) {
        Ok(r) => r,
        Err(motivo) => return Ok(serde_json::json!({"error": motivo})),
    };
    let ocupados: Vec<String> = payload
        .get("ocupados")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let por = match rol_firmante(&requeridas, &ocupados) {
        Ok(p) => p,
        Err(motivo) => return Ok(serde_json::json!({"error": motivo})),
    };
    let filas = filas_de(payload.get("filas"));
    let firma = payload
        .get("firma")
        .and_then(Value::as_object)
        .and_then(|o| Some((o.get("harness")?.as_str()?, o.get("sesion")?.as_str()?)));
    if let Err(motivo) = doble_firma(&filas, pr, sha, &por, firma, &requeridas) {
        return Ok(serde_json::json!({"error": motivo}));
    }
    Ok(serde_json::json!({"por": por}))
}

/// `request.policy`: the required roles for a PR with/without UI.
pub fn op_policy(payload: &Value) -> Result<Value, String> {
    let ui = payload.get("ui").and_then(Value::as_bool).unwrap_or(true);
    let firmas_config = match configuradas(payload) {
        Some(firmas) => Some(firmas),
        // The caller stopped gathering it (RUST-93B1): resolve `project`
        // from disk, or refuse with its recipe.
        None => match firmas_desde_disco(payload, ui) {
            Ok(firmas) => firmas,
            Err(motivo) => return Ok(serde_json::json!({"error": motivo})),
        },
    };
    match politica(ui, firmas_config.as_deref()) {
        Ok(roles) => Ok(serde_json::json!({"roles": roles})),
        Err(motivo) => Ok(serde_json::json!({"error": motivo})),
    }
}

/// `request.ui`: the only UI rule of a PR (`ui_de_pr`), over gathered
/// inputs: the declared config (`falso`, `lista` of globs, or other), one
/// entry per receipt. Fail closed: without deciding data it stays UI.
pub fn op_ui(payload: &Value) -> Result<Value, String> {
    let pr = payload
        .get("pr")
        .and_then(Value::as_u64)
        .ok_or_else(|| "request.ui: falta `pr` (número de la PR)".to_string())?;
    let declarado = payload
        .get("declarado")
        .and_then(Value::as_str)
        .unwrap_or("otro");
    let mut encontrado = false;
    let mut respuesta: Option<bool> = None;
    if let Some(recibos) = payload.get("recibos").and_then(Value::as_array) {
        for recibo in recibos {
            if recibo.get("pr").and_then(Value::as_u64) != Some(pr) {
                continue;
            }
            encontrado = true;
            let tiene_preview = recibo
                .get("tiene_preview")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let preview = recibo
                .get("preview")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let pide = recibo
                .get("pide_preview")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let globs = recibo.get("globs").and_then(Value::as_bool);
            let decide: Option<bool> = if declarado == "falso" {
                Some(pide)
            } else if declarado == "lista" {
                Some(pide || globs.unwrap_or(false))
            } else if !tiene_preview || preview {
                Some(true)
            } else {
                None
            };
            if decide.is_some() {
                respuesta = decide;
                break;
            }
        }
    }
    Ok(match respuesta {
        Some(ui) => serde_json::json!({"ui": ui}),
        None => {
            if encontrado {
                serde_json::json!({"ui": false})
            } else {
                serde_json::json!({"ui": Value::Null})
            }
        }
    })
}

/// `request.candados`: the live `candados_ok` authorization
/// (`candados_ok_vigente`): the explicit one, or the one registered over
/// the head. Fail closed: an old receipt without the head never inherits.
pub fn op_candados(payload: &Value) -> Result<Value, String> {
    let pr = payload
        .get("pr")
        .and_then(Value::as_u64)
        .ok_or_else(|| "request.candados: falta `pr` (número de la PR)".to_string())?;
    let explicito = texto(payload.get("explicito")).unwrap_or_default();
    if !explicito.trim().is_empty() {
        return Ok(serde_json::json!({"motivo": explicito}));
    }
    let head = texto(payload.get("head"));
    if let Some(recibos) = payload.get("recibos").and_then(Value::as_array) {
        for recibo in recibos {
            if recibo.get("pr").and_then(Value::as_u64) != Some(pr) {
                continue;
            }
            let motivo = recibo
                .get("candados_ok")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            if motivo.is_empty() {
                continue;
            }
            let fijado = texto(recibo.get("candados_ok_head"));
            let esperado = head.clone().or_else(|| texto(recibo.get("pr_head")));
            if fijado.is_some() && fijado == esperado {
                return Ok(serde_json::json!({"motivo": motivo}));
            }
        }
    }
    Ok(serde_json::json!({"motivo": Value::Null}))
}

/// `request.candados_stamp`: the receipt fields `--candados-ok` authorizes
/// (`_registrar_candados_ok`): the motive plus the head it authorizes
/// (the receipt's `pr_head`, or the approving `sha`), with the verified
/// session when there is one. No motive, no stamp.
pub fn op_candados_stamp(payload: &Value) -> Result<Value, String> {
    let motivo = texto(payload.get("motivo")).unwrap_or_default();
    let motivo = motivo.trim().to_string();
    if motivo.is_empty() {
        return Ok(serde_json::json!({"cambios": Value::Null}));
    }
    let mut cambios = Map::new();
    cambios.insert("candados_ok".to_string(), Value::String(motivo));
    let fijado = texto(payload.get("sha"))
        .filter(|s| !s.is_empty())
        .or_else(|| texto(payload.get("pr_head")).filter(|s| !s.is_empty()));
    if let Some(head) = fijado {
        cambios.insert("candados_ok_head".to_string(), Value::String(head));
    }
    if let Some(firma) = payload.get("firma").and_then(Value::as_object) {
        let sello = [
            ("buzon", "buzon"),
            ("harness", "harness"),
            ("sesion", "sesion"),
        ]
        .iter()
        .filter_map(|(de, a)| {
            firma
                .get(*de)
                .and_then(Value::as_str)
                .map(|s| ((*a).to_string(), Value::String(s.to_string())))
        })
        .collect::<Map<_, _>>();
        if !sello.is_empty() {
            cambios.insert("candados_ok_firma".to_string(), Value::Object(sello));
        }
    }
    Ok(serde_json::json!({"cambios": cambios}))
}

/// `request.double_sign`: PO-TECNICO over gathered rows (`_rechazar_doble_firma`).
pub fn op_double_sign(payload: &Value) -> Result<Value, String> {
    let pr = payload
        .get("pr")
        .and_then(Value::as_u64)
        .ok_or_else(|| "request.double_sign: falta `pr` (número de la PR)".to_string())?;
    let sha = payload
        .get("sha")
        .and_then(Value::as_str)
        .ok_or_else(|| "request.double_sign: falta `sha` (head exacto)".to_string())?;
    let por = payload
        .get("por")
        .and_then(Value::as_str)
        .ok_or_else(|| "request.double_sign: falta `por` (rol que firma)".to_string())?;
    let filas = filas_de(payload.get("filas"));
    let firma = payload
        .get("firma")
        .and_then(Value::as_object)
        .and_then(|o| Some((o.get("harness")?.as_str()?, o.get("sesion")?.as_str()?)));
    let todos: Vec<String> = ROLES.iter().map(|r| r.to_string()).collect();
    match doble_firma(&filas, pr, sha, por, firma, &todos) {
        Ok(()) => Ok(serde_json::json!({"ok": true})),
        Err(motivo) => Ok(serde_json::json!({"error": motivo})),
    }
}
