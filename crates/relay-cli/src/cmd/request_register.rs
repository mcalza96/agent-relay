//! `relay request register-pr --payload-json` (RUST-62): the register/open_pr/
//! engine_register decision core behind a bridge op.
//!
//! Receives gathered inputs from Python and returns the decided JSON on
//! stdout. Same signature as `rules --payload-json` (RUST-43): `git` and
//! `gh` stay caller-side; every op is pure over the payload. Errors come
//! back as `{"error": "..."}` with the exact Spanish wording, so the bridge
//! raises the same `ValueError` the Python rule raised.
#![forbid(unsafe_code)]

use relay_request::register_pr::validacion::{
    aplica, entrega_corresponde, head_de_pr, motivo_espera, pr_heredada, validar_registro,
    Observada,
};
use relay_request::register_pr::{
    debe_reusar, es_reintentable, exigir_unica, otras_ajenas, previa_sin_pr, rama_de_recibos,
    ticket_de, Ajena, Lanzamiento, PullLista, Recibo,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn uso() -> i32 {
    eprintln!("uso: relay request register-pr --payload-json {{\"op\":OP, ...}}");
    2
}

fn responder(salida: Value) -> i32 {
    println!(
        "{}",
        serde_json::to_string(&salida).unwrap_or_else(|_| "{}".to_string())
    );
    0
}

fn fallar(motivo: String) -> i32 {
    eprintln!("relay request register-pr: {motivo}");
    1
}

fn mapa(valor: Option<&Value>) -> BTreeMap<String, String> {
    valor
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn mapa_ticket(valor: Option<&Value>) -> BTreeMap<String, String> {
    mapa(valor)
}

fn lista_recibos(valor: Option<&Value>) -> Vec<Recibo> {
    serde_json::from_value(valor.cloned().unwrap_or(Value::Null)).unwrap_or_default()
}

fn lista_lanzamientos(valor: Option<&Value>) -> Vec<Lanzamiento> {
    serde_json::from_value(valor.cloned().unwrap_or(Value::Null)).unwrap_or_default()
}

fn lista_pulls(valor: Option<&Value>) -> Vec<PullLista> {
    serde_json::from_value(valor.cloned().unwrap_or(Value::Null)).unwrap_or_default()
}

fn lista_ajenas(valor: Option<&Value>) -> Vec<Ajena> {
    serde_json::from_value(valor.cloned().unwrap_or(Value::Null)).unwrap_or_default()
}

fn cadena(valor: Option<&Value>) -> Option<String> {
    valor.and_then(Value::as_str).map(str::to_string)
}

fn entero(valor: Option<&Value>) -> Option<u64> {
    valor.and_then(Value::as_u64)
}

fn logico(valor: Option<&Value>) -> bool {
    valor.and_then(Value::as_bool).unwrap_or(false)
}

fn observada_de(valor: Option<&Value>) -> Result<Observada, String> {
    serde_json::from_value(valor.cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("observada: {e}"))
}

/// Serves one bridge operation; the decided JSON goes to stdout.
pub fn ejecutar(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        return uso();
    };
    let Some(crudo) = args.get(indice + 1) else {
        return uso();
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay request register-pr: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(Value::as_str).unwrap_or("");
    match op {
        "es_reintentable" => {
            let regla = payload.get("regla").and_then(Value::as_str).unwrap_or("");
            let motivo = payload.get("motivo").and_then(Value::as_str).unwrap_or("");
            responder(json!({"reintentable": es_reintentable(regla, motivo)}))
        }
        "ticket_de" => {
            let por_id = mapa_ticket(payload.get("por_id"));
            let pid = payload.get("pid").and_then(Value::as_str).unwrap_or("");
            let ticket = ticket_de(
                payload.get("recibo_ticket").and_then(Value::as_str),
                &por_id,
                pid,
            );
            responder(json!({"ticket": ticket}))
        }
        "rama_de_pr" => {
            let recibos = lista_recibos(payload.get("recibos"));
            let por_id = mapa_ticket(payload.get("por_id"));
            let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
            match rama_de_recibos(&recibos, &por_id, ticket) {
                Some((rama, pr)) => responder(json!({"rama": rama, "pr": pr})),
                None => responder(json!({"ninguna": true})),
            }
        }
        "reusar_rama" => {
            let retry = logico(payload.get("retry"));
            let linea = cadena(payload.get("linea"));
            if !debe_reusar(retry, linea.as_deref()) {
                return responder(json!({"ninguno": true}));
            }
            let recibos = lista_recibos(payload.get("recibos"));
            let por_id = mapa_ticket(payload.get("por_id"));
            let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
            match rama_de_recibos(&recibos, &por_id, ticket) {
                Some((rama, pr)) => responder(json!({
                    "rama_pr": rama, "branch": rama, "pr_retry": pr,
                })),
                None => {
                    let pid = payload.get("pid").and_then(Value::as_str).unwrap_or("");
                    let lanzamientos = lista_lanzamientos(payload.get("lanzamientos"));
                    let cabezas = mapa(payload.get("cabezas"));
                    match previa_sin_pr(&recibos, &por_id, ticket, pid, &lanzamientos, &cabezas) {
                        Some(p) => responder(json!({
                            "base_previa": p.base,
                            "intento_previo": p.intento,
                            "rama_previa": p.rama,
                        })),
                        None => responder(json!({"ninguno": true})),
                    }
                }
            }
        }
        "ajenas" => {
            let lanzamientos = lista_lanzamientos(payload.get("lanzamientos"));
            let recibos = lista_recibos(payload.get("recibos"));
            let por_id = mapa_ticket(payload.get("por_id"));
            let pid = payload.get("pid").and_then(Value::as_str).unwrap_or("");
            let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
            let rama_propia = payload.get("rama_propia").and_then(Value::as_str);
            let sha = payload.get("sha").and_then(Value::as_str).unwrap_or("");
            let pulls = lista_pulls(payload.get("pulls"));
            let ilegibles: Vec<String> = payload
                .get("ilegibles")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let ajenas = otras_ajenas(
                &lanzamientos,
                &recibos,
                &por_id,
                pid,
                ticket,
                rama_propia,
                sha,
                &pulls,
                &ilegibles,
            );
            responder(json!({"ajenas": ajenas}))
        }
        "exigir" => {
            let ajenas = lista_ajenas(payload.get("ajenas"));
            let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
            let sha = payload.get("sha").and_then(Value::as_str).unwrap_or("");
            let propia = entero(payload.get("propia"));
            match exigir_unica(&ajenas, ticket, sha, propia) {
                Ok(cierres) => responder(json!({"cierres": cierres
                    .iter()
                    .map(|c| match c {
                        relay_request::register_pr::DecisionAjenas::Cerrar { pr, pedido } =>
                            json!({"pr": pr, "pedido": pedido}),
                    })
                    .collect::<Vec<_>>()})),
                Err(motivo) => responder(json!({"error": motivo})),
            }
        }
        "motivo_espera" => {
            let salida = motivo_espera(
                payload.get("estado").and_then(Value::as_str).unwrap_or(""),
                entero(payload.get("pr")),
                payload.get("linea").and_then(Value::as_str),
                payload.get("pid").and_then(Value::as_str).unwrap_or(""),
                payload
                    .get("pendientes_sin_este")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize,
                entero(payload.get("linea_pr")),
                logico(payload.get("linea_corrige")),
                logico(payload.get("linea_existe")),
                payload.get("linea_estado").and_then(Value::as_str),
                logico(payload.get("integrada")),
            );
            match salida {
                Some((motivo, pm)) => responder(json!({"motivo": motivo, "pm": pm})),
                None => responder(json!({"ninguno": true})),
            }
        }
        "validar_registro" => {
            let observada = match observada_de(payload.get("observada")) {
                Ok(o) => o,
                Err(e) => return fallar(e),
            };
            let sha_dado = cadena(payload.get("sha_dado"));
            let sha_resuelto = cadena(payload.get("sha_resuelto"));
            match validar_registro(
                payload.get("estado").and_then(Value::as_str).unwrap_or(""),
                entero(payload.get("pr_dato")),
                payload.get("pr").and_then(Value::as_u64).unwrap_or(0),
                payload.get("rama_dada").and_then(Value::as_str),
                sha_dado.as_deref(),
                sha_resuelto.as_deref(),
                logico(payload.get("reubicando")),
                payload.get("repo_dado").and_then(Value::as_str),
                &observada,
                None,
                payload.get("vieja_cerrada").and_then(Value::as_bool),
                payload.get("mismo_head").and_then(Value::as_bool),
                payload.get("contiene").and_then(Value::as_bool),
                payload.get("pid").and_then(Value::as_str).unwrap_or(""),
                payload.get("linea").and_then(Value::as_str),
            ) {
                Ok(reemplazo) => responder(json!({"reemplazo": reemplazo})),
                Err(motivo) => responder(json!({"error": motivo})),
            }
        }
        "entrega_corresponde" => {
            let entrada = mapa(payload.get("entrada"));
            let datos = mapa(payload.get("datos"));
            match entrega_corresponde(&entrada, &datos) {
                Ok(()) => responder(json!({"corresponde": true})),
                Err(motivo) => responder(json!({"error": motivo})),
            }
        }
        "head_de_pr" => {
            let numero = payload.get("pr").and_then(Value::as_u64).unwrap_or(0);
            let cabezas: Vec<Option<String>> = payload
                .get("cabezas")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            match head_de_pr(numero, &cabezas) {
                Ok(head) => responder(json!({"head": head})),
                Err(motivo) => responder(json!({"error": motivo})),
            }
        }
        "pr_heredada" => responder(json!({
            "heredada": pr_heredada(entero(payload.get("pr_dato")), entero(payload.get("pr")).unwrap_or(0)),
        })),
        "aplica" => responder(json!({
            "aplica": aplica(
                payload.get("estado").and_then(Value::as_str).unwrap_or(""),
                entero(payload.get("pr")),
                payload.get("pr_head").and_then(Value::as_str),
                payload.get("commit").and_then(Value::as_str),
                logico(payload.get("reubicada")),
                logico(payload.get("reubicando")),
                logico(payload.get("excepcion")),
                logico(payload.get("espera")),
                payload.get("linea").and_then(Value::as_str),
                logico(payload.get("integrada")),
                payload.get("pendientes_sin_este").and_then(Value::as_u64).unwrap_or(0) as usize,
                logico(payload.get("gate_vigente")),
                logico(payload.get("registro_reciente")),
                logico(payload.get("lote_con_pr_propia")),
                logico(payload.get("comentario_merge")),
            ),
        })),
        _ => fallar(format!("op desconocida: {op}")),
    }
}
