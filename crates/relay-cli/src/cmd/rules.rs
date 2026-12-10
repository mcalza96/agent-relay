//! `relay rules --payload-json` (RUST-43): process rules over gathered inputs.
//!
//! Receives the bridge payload from Python and returns the decided JSON on
//! stdout. Same signature as `gate --payload-json` (RUST-41): every op is
//! pure over the payload except `files.nucleo`, which lists the tree through
//! `relay-git` (D4) and returns typed errors the bridge raises.
#![forbid(unsafe_code)]

use relay_git::GitCli;
use relay_rules::{deuda, diff, files, locks, presign, red, ticket, trailer};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn uso() -> i32 {
    eprintln!("uso: relay rules --payload-json {{\"op\":OP, ...}}");
    2
}

fn cadena_lista(valor: Option<&Value>) -> Vec<String> {
    valor
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn conjunto(valor: Option<&Value>) -> BTreeSet<String> {
    BTreeSet::from_iter(cadena_lista(valor))
}

pub(crate) fn responder(salida: Value) -> i32 {
    println!(
        "{}",
        serde_json::to_string(&salida).unwrap_or_else(|_| "{}".to_string())
    );
    0
}

pub(crate) fn fallar(motivo: String) -> i32 {
    eprintln!("relay rules: {motivo}");
    1
}

fn entrada_de(valor: Option<&Value>) -> Result<presign::Entrada, String> {
    serde_json::from_value(valor.cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("entrada: {e}"))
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
            eprintln!("relay rules: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(Value::as_str).unwrap_or("");
    match op {
        "ticket.parsear" => {
            let md = payload.get("md").and_then(Value::as_str).unwrap_or("");
            match ticket::Ticket::parsear(md) {
                Ok(t) => responder(json!({"ticket": t})),
                Err(e) => fallar(e.to_string()),
            }
        }
        "ticket.exigir_archivos" => {
            let md = payload.get("md").and_then(Value::as_str).unwrap_or("");
            match ticket::Ticket::exigir_archivos(md) {
                Ok(archivos) => responder(json!({"archivos": archivos})),
                Err(e) => fallar(e.to_string()),
            }
        }
        "presign.chequear" => match entrada_de(payload.get("entrada")) {
            Ok(e) => responder(json!(presign::chequear(&e))),
            Err(e) => fallar(e),
        },
        "files.neto" => {
            let numstat = payload.get("numstat").and_then(Value::as_str).unwrap_or("");
            responder(json!({"neto": files::neto_python(numstat)}))
        }
        "files.renames" => {
            let git = payload
                .get("name_status")
                .and_then(Value::as_str)
                .unwrap_or("");
            let movidos = payload
                .get("movidos_status")
                .and_then(Value::as_str)
                .unwrap_or("");
            let tabla: BTreeMap<String, (String, String)> =
                serde_json::from_value(payload.get("tabla").cloned().unwrap_or(Value::Null))
                    .unwrap_or_default();
            let base = files::renames_por_git(git);
            let extra = files::renames_de_movidos(movidos, &tabla);
            responder(json!({"renames": files::combinar_renames(base, extra)}))
        }
        "files.nucleo" => {
            let scripts = payload.get("scripts").and_then(Value::as_str).unwrap_or("");
            match files::nucleo(&GitCli, &PathBuf::from(scripts)) {
                Ok(rutas) => responder(json!({"nucleo": rutas})),
                Err(e) => fallar(e.to_string()),
            }
        }
        "locks.veredicto" => {
            let hay = payload
                .get("hay_borrados")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let motivo = payload.get("motivo").and_then(Value::as_str).unwrap_or("");
            let resumen = payload.get("resumen").and_then(Value::as_str).unwrap_or("");
            match locks::veredicto(hay, motivo, resumen) {
                locks::Veredicto::Verde => responder(json!({"veredicto": "verde"})),
                locks::Veredicto::ConMotivo(m) => {
                    responder(json!({"veredicto": "con_motivo", "motivo": m}))
                }
                locks::Veredicto::Rechazo(t) => {
                    responder(json!({"veredicto": "rechazo", "texto": t}))
                }
            }
        }
        "red.solo_prosa" => responder(
            json!({"solo_prosa": red::solo_prosa(&cadena_lista(payload.get("cambiados")))}),
        ),
        "red.tests_del_pr" => {
            let cambiados = cadena_lista(payload.get("cambiados"));
            let globs = payload.get("globs").and_then(Value::as_str).unwrap_or("");
            let en_head = conjunto(payload.get("en_head"));
            responder(json!({"tests": red::tests_del_pr(&cambiados, &en_head, globs)}))
        }
        "red.ruta_solo_tests" => {
            let cambiados = cadena_lista(payload.get("cambiados"));
            let hay = payload
                .get("hay_tests_glob")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let globs = payload.get("globs").and_then(Value::as_str).unwrap_or("");
            responder(json!({"solo_tests": red::ruta_solo_tests(&cambiados, hay, globs).is_some()}))
        }
        "red.es_test" => {
            let ruta = payload.get("ruta").and_then(Value::as_str).unwrap_or("");
            let globs = payload.get("globs").and_then(Value::as_str).unwrap_or("");
            responder(json!({"es_test": red::es_test(ruta, globs)}))
        }
        "red.pruebas_en_diff" => {
            let diff = payload.get("diff").and_then(Value::as_str).unwrap_or("");
            let globs = payload.get("globs").and_then(Value::as_str).unwrap_or("");
            responder(json!({"rutas": red::pruebas_en_diff(diff, globs)}))
        }
        "deuda.topes" => {
            let txt = payload
                .get("deuda_txt")
                .and_then(Value::as_str)
                .unwrap_or("");
            match deuda::parse_deuda(Some(txt)) {
                Ok(d) => responder(json!({"topes": deuda::topes_r5(&d)})),
                Err(e) => fallar(e.to_string()),
            }
        }
        "diff.parsear" => {
            let diff = payload.get("diff").and_then(Value::as_str).unwrap_or("");
            responder(json!({"archivos": diff::parse_diff(diff)}))
        }
        "trailer.cierres" => {
            let log = payload.get("log").and_then(Value::as_str).unwrap_or("");
            let tickets: Vec<String> = trailer::tickets_con_cierra(log).into_iter().collect();
            responder(json!({"tickets": tickets}))
        }
        "trailer.ticket_de_pedido" => {
            let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
            responder(json!({"ticket": trailer::ticket_de_pedido(id)}))
        }
        "trailer.pm_de_pedido" => {
            let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
            responder(json!({"pm": trailer::pm_de_pedido(id)}))
        }
        "trailer.tickets_de_pedidos" => {
            let tickets: BTreeMap<String, Option<String>> = cadena_lista(payload.get("ids"))
                .into_iter()
                .map(|id| {
                    let ticket = trailer::ticket_de_pedido(&id);
                    (id, ticket)
                })
                .collect();
            responder(json!({"tickets": tickets}))
        }
        "trailer.declara_parte" => {
            let titulo = payload.get("titulo").and_then(Value::as_str).unwrap_or("");
            let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
            responder(json!({"parte": trailer::declara_parte(titulo, ticket)}))
        }
        "trailer.cierra_titulo" => {
            let titulo = payload.get("titulo").and_then(Value::as_str).unwrap_or("");
            let declaradas = payload
                .get("declaradas")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            responder(json!({"cierra": trailer::cierra_titulo(titulo, declaradas as usize)}))
        }
        "trailer.ganadora" => {
            let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
            let declaradas = payload
                .get("declaradas")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let candidatas: Vec<trailer::Candidata> = payload
                .get("candidatas")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|c| trailer::Candidata {
                            titulo: c
                                .get("titulo")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            sha: c.get("sha").and_then(Value::as_str).map(str::to_string),
                            en_main: c.get("en_main").and_then(Value::as_bool).unwrap_or(false),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let indice = trailer::ganadora(&candidatas, ticket, declaradas as usize);
            responder(json!({"indice": indice}))
        }
        "trailer.motivo_cierre" => {
            let numero = payload.get("numero").and_then(Value::as_u64);
            responder(json!({"motivo": trailer::motivo_cierre(numero)}))
        }
        _ => fallar(format!("op desconocida: {op}")),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn tickets_de_pedidos_resuelve_el_lote() {
        let ids = vec![
            "T-1--PM-x--001".to_string(),
            "T-1".to_string(),
            "--PM-x".to_string(),
            String::new(),
        ];
        let tickets: BTreeMap<String, Option<String>> = ids
            .into_iter()
            .map(|id| {
                let ticket = trailer::ticket_de_pedido(&id);
                (id, ticket)
            })
            .collect();
        assert_eq!(
            tickets.get("T-1--PM-x--001").cloned().flatten().as_deref(),
            Some("T-1")
        );
        assert_eq!(
            tickets.get("T-1").cloned().flatten().as_deref(),
            Some("T-1")
        );
        assert!(tickets.get("--PM-x").cloned().flatten().is_none());
        assert!(tickets.get("").cloned().flatten().is_none());
    }
}
