//! RUST-61: the `request.*` bridge ops of signing (I3).
//!
//! Thin JSON wrappers over [`crate::firmar`]: they read the gathered
//! payload (rows, mailbox roles, same-tree map) and answer the decided
//! JSON. Errors come back as `{"error": "..."}` with the exact Spanish
//! wording, so the bridge raises the same `ValueError` the Python did.
#![forbid(unsafe_code)]

use crate::firmar::{doble_firma, politica, rol_firmante};
use relay_rules::trailer::sha_valido;
use serde_json::{Map, Value};

fn texto(valor: Option<&Value>) -> Option<String> {
    valor.and_then(Value::as_str).map(str::to_string)
}

/// `request.ui` as a direct call: the only UI rule of a PR over gathered
/// receipts (one entry per receipt, with `tiene_preview`, `preview`,
/// `pide_preview` and `globs`). `declarado` is the declared config shape
/// (`falso`, `lista` of globs, or other). Fail closed: without deciding
/// data it stays UI (`None` when no receipt matches the PR).
pub fn ui(pr: u64, declarado: &str, recibos: &[Value]) -> Option<bool> {
    let mut encontrado = false;
    let mut respuesta: Option<bool> = None;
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
    match respuesta {
        Some(ui) => Some(ui),
        None => {
            if encontrado {
                Some(false)
            } else {
                None
            }
        }
    }
}

/// `request.candados` as a direct call: the live `candados_ok`
/// authorization — the explicit one, or the one registered over the
/// head. Fail closed: an old receipt without the head never inherits.
pub fn candados(
    pr: u64,
    explicito: Option<&str>,
    head: Option<&str>,
    recibos: &[Value],
) -> Option<String> {
    let explicito = explicito.unwrap_or_default();
    if !explicito.trim().is_empty() {
        return Some(explicito.to_string());
    }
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
        let esperado = head
            .map(str::to_string)
            .or_else(|| texto(recibo.get("pr_head")));
        if fijado.is_some() && fijado == esperado {
            return Some(motivo);
        }
    }
    None
}

/// `request.candados_stamp` as a direct call: the receipt fields
/// `--candados-ok` authorizes — the motive plus the head it authorizes
/// (`head_fijado`: the receipt's `pr_head`, or the approving `sha`),
/// with the verified session when there is one. No motive, no stamp.
pub fn candados_stamp(
    motivo: &str,
    head_fijado: Option<&str>,
    firma: Option<&Map<String, Value>>,
) -> Option<Map<String, Value>> {
    let motivo = motivo.trim();
    if motivo.is_empty() {
        return None;
    }
    let mut cambios = Map::new();
    cambios.insert("candados_ok".to_string(), Value::String(motivo.to_string()));
    let fijado = head_fijado.filter(|s| !s.is_empty());
    if let Some(head) = fijado {
        cambios.insert(
            "candados_ok_head".to_string(),
            Value::String(head.to_string()),
        );
    }
    if let Some(firma) = firma {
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
    Some(cambios)
}

/// `request.approve` as a direct call: validates the `aprobar` decision
/// (role, identity checked by the caller, single signature per actor).
/// `Err` carries the recipe the caller surfaces.
pub fn approve(
    pr: u64,
    sha: &str,
    ui: bool,
    firmas_config: Option<&[String]>,
    ocupados: &[String],
    filas: &[Map<String, Value>],
    firma: Option<(&str, &str)>,
) -> Result<String, String> {
    if !sha_valido(sha) {
        return Err("--sha debe ser un SHA hexadecimal de 7 a 40 caracteres".to_string());
    }
    let requeridas = politica(ui, firmas_config)?;
    let por = rol_firmante(&requeridas, ocupados)?;
    doble_firma(filas, pr, sha, &por, firma, &requeridas)?;
    Ok(por)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn approve_acepta_sha_abreviado() {
        let configuradas = ["tecnica".to_string()];
        let ocupados = ["tecnica".to_string()];
        let filas: Vec<Map<String, Value>> = Vec::new();
        assert_eq!(
            approve(
                1,
                "abc1234",
                false,
                Some(&configuradas),
                &ocupados,
                &filas,
                None
            ),
            Ok("tecnica".to_string())
        );
    }
}
