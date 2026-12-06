//! `relay status --payload-json` (RUST-70): the board bridge back-end.
//!
//! Serves the coarse board bridges: one JSON operation per Python one-liner
//! (`filas`, `sincronizar`, `frenar`...), plus the two fine-grained decisions
//! the Python derivation still gathers for (`estado_de`, `derivar`). The row
//! commands themselves run natively in [`super::status_native`].
#![forbid(unsafe_code)]

use super::puente_json::{
    cadena, error_status, lista_cadenas, opt_cadena, rechazo, responder, uso,
};
use super::{status_freno, status_puente};
use relay_board::{archivo, status};
use relay_core::entorno::Sistema;
use relay_git::GitCli;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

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
            eprintln!("relay status: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(Value::as_str).unwrap_or("");
    let sistema = Sistema;
    match op {
        "status.estado_de" => {
            responder(json!({"ok": true, "estado": status::estado_de(&cadena(&payload, "celda"))}))
        }
        "status.derivar" => {
            let hechos = status::Hechos {
                celda: cadena(&payload, "celda"),
                entregas: payload
                    .get("entregas")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(entrega_de).collect())
                    .unwrap_or_default(),
                hay_vivos: payload
                    .get("hay_vivos")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                lanzamientos: payload
                    .get("lanzamientos")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .map(|e| status::Lanzamiento {
                                ticket: cadena(e, "ticket"),
                                ts: cadena(e, "ts"),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                n_declaradas: payload
                    .get("n_declaradas")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize,
                trailer_cerrado: payload.get("trailer_cerrado").and_then(Value::as_bool),
                pr_cerrado: payload.get("pr_cerrado").and_then(Value::as_bool),
                pr_motivo: opt_cadena(&payload, "pr_motivo"),
            };
            let r = status::derivar(&cadena(&payload, "ticket"), &hechos);
            responder(
                json!({"ok": true, "escrito": r.escrito, "derivado": r.derivado,
                "motivo": r.motivo, "falta_cierre": r.falta_cierre}),
            )
        }
        "status.siguiente_parte" => {
            let declaradas: Vec<(String, Vec<String>)> = payload
                .get("declaradas")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|d| (cadena(d, "nombre"), lista_cadenas(d.get("deps"))))
                        .collect()
                })
                .unwrap_or_default();
            let n = payload
                .get("n_entregas")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let anterior = payload
                .get("anterior_en_main")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let (siguiente, anterior, deps) = status::siguiente_parte(&declaradas, n, anterior);
            responder(
                json!({"ok": true, "siguiente": siguiente, "anterior": anterior, "deps": deps}),
            )
        }
        "status.texto_auto" => match status::texto_auto(
            &cadena(&payload, "derivado"),
            &cadena(&payload, "motivo"),
            &cadena(&payload, "hoy"),
            &cadena(&payload, "anterior"),
        ) {
            Ok(texto) => responder(json!({"ok": true, "texto": texto})),
            Err(e) => error_status(e),
        },
        "status.escribir_celdas" => {
            let planes: BTreeMap<String, (String, String)> = payload
                .get("planes")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| (k.clone(), (cadena(v, "texto"), cadena(v, "actualizado"))))
                        .collect()
                })
                .unwrap_or_default();
            match status::escribir_celdas(&cadena(&payload, "contenido"), &planes) {
                Ok(contenido) => responder(json!({"ok": true, "contenido": contenido})),
                Err(e) => error_status(e),
            }
        }
        "status.escribir_columna" => {
            let n = payload.get("n").and_then(Value::as_u64).unwrap_or(0) as usize;
            match status::escribir_columna(
                &cadena(&payload, "contenido"),
                &cadena(&payload, "ticket"),
                n,
                &cadena(&payload, "valor"),
            ) {
                Ok(contenido) => responder(json!({"ok": true, "contenido": contenido})),
                Err(e) => error_status(e),
            }
        }
        "status.deps_parse" => {
            match status::deps_de_argumento(&cadena(&payload, "ticket"), &cadena(&payload, "deps"))
            {
                Ok(ids) => responder(json!({"ok": true, "ids": ids})),
                Err(e) => error_status(e),
            }
        }
        "status.validar_marcar" => {
            match status::validar_marcar(
                &cadena(&payload, "ticket"),
                &cadena(&payload, "nuevo"),
                opt_cadena(&payload, "nota").as_deref(),
            ) {
                Ok(()) => responder(json!({"ok": true})),
                Err(e) => error_status(e),
            }
        }
        "status.decidir" => {
            let celdas_actual = lista_cadenas(payload.get("celdas_actual"));
            match status::decidir(
                &cadena(&payload, "ticket"),
                &celdas_actual,
                &cadena(&payload, "estado"),
                opt_cadena(&payload, "nota").as_deref(),
                opt_cadena(&payload, "hoy").as_deref(),
                &cadena(&payload, "ahora"),
                &cadena(&payload, "verbo"),
            ) {
                Ok(d) => responder(
                    json!({"ok": true, "texto": d.texto, "actualizado": d.actualizado, "anterior": d.anterior}),
                ),
                Err(e) => error_status(e),
            }
        }
        "status.validar_pm" => {
            match status::validar_pm(&cadena(&payload, "ticket"), &cadena(&payload, "pm")) {
                Ok(()) => responder(json!({"ok": true})),
                Err(e) => error_status(e),
            }
        }
        "status.fila_alta" => match status::fila_alta(
            &cadena(&payload, "ticket"),
            &cadena(&payload, "titulo"),
            &cadena(&payload, "pm"),
            &cadena(&payload, "depende"),
            opt_cadena(&payload, "hoy").as_deref(),
            &cadena(&payload, "ahora"),
            &cadena(&payload, "rel"),
        ) {
            Ok(fila) => responder(json!({"ok": true, "fila": fila})),
            Err(e) => error_status(e),
        },
        "status.candidatas" => {
            let filas: Vec<Value> = status::candidatas(&cadena(&payload, "contenido"))
                .into_iter()
                .map(|c| json!({"indice": c.indice, "ticket": c.ticket, "celdas": c.celdas}))
                .collect();
            responder(json!({"ok": true, "filas": filas}))
        }
        "status.revisar" => responder(
            json!({"ok": true, "flags": status::revisar(&cadena(&payload, "ruta"), &cadena(&payload, "contenido"))}),
        ),
        "status.veredicto" => {
            let (estado, nota) = status::veredicto(
                lado_de(payload.get("err_main")).as_ref(),
                lado_de(payload.get("err_head")).as_ref(),
                &cadena(&payload, "nota_base"),
                &lista_cadenas(payload.get("retrocedidos")),
                &cadena(&payload, "estado_ok"),
            );
            responder(json!({"ok": true, "estado": estado, "nota": nota}))
        }
        "status.nota_revision" => responder(json!({"ok": true, "nota": status::nota_revision(
            payload.get("comparados").and_then(Value::as_u64).unwrap_or(0) as usize,
            payload.get("omitido").and_then(Value::as_str),
            &lista_cadenas(payload.get("retrocedidos")),
            &cadena(&payload, "estado_ok"),
        )})),
        "status.marcar" => match super::status_native::marcar(
            &GitCli,
            &Sistema,
            &cadena(&payload, "raiz"),
            &cadena(&payload, "ticket"),
            &cadena(&payload, "nuevo"),
            opt_cadena(&payload, "nota").as_deref(),
            opt_cadena(&payload, "hoy").as_deref(),
        ) {
            Ok(salida) => responder(json!({"ok": true, "salida": salida})),
            Err(e) => rechazo(format!("{e:#}")),
        },
        "status.reactivar" => match super::status_native::reactivar(
            &GitCli,
            &Sistema,
            &Sistema,
            &cadena(&payload, "raiz"),
            &cadena(&payload, "ticket"),
            &cadena(&payload, "nota"),
            opt_cadena(&payload, "hoy").as_deref(),
        ) {
            Ok((salida, estado)) => {
                responder(json!({"ok": true, "salida": salida, "estado": estado}))
            }
            Err(e) => rechazo(format!("{e:#}")),
        },
        "status.alta" => match super::status_filas::alta(
            &GitCli,
            &Sistema,
            &Sistema,
            &cadena(&payload, "raiz"),
            &cadena(&payload, "ticket"),
            &cadena(&payload, "titulo"),
            &cadena(&payload, "pm"),
            match opt_cadena(&payload, "depende").as_deref() {
                Some(d) if !d.is_empty() => d,
                _ => "—",
            },
            opt_cadena(&payload, "hoy").as_deref(),
        ) {
            Ok(salida) => responder(json!({"ok": true, "salida": salida})),
            Err(e) => rechazo(format!("{e:#}")),
        },
        "status.depende" => match super::status_filas::depende(
            &GitCli,
            &cadena(&payload, "raiz"),
            &cadena(&payload, "ticket"),
            &cadena(&payload, "deps"),
        ) {
            Ok(salida) => responder(json!({"ok": true, "salida": salida})),
            Err(e) => rechazo(format!("{e:#}")),
        },
        "status.reasignar" => match super::status_filas::reasignar(
            &GitCli,
            &cadena(&payload, "raiz"),
            &cadena(&payload, "ticket"),
            &cadena(&payload, "pm"),
        ) {
            Ok(salida) => responder(json!({"ok": true, "salida": salida})),
            Err(e) => rechazo(format!("{e:#}")),
        },
        "status.migrar" => {
            match super::status_filas::migrar(
                &GitCli,
                &cadena(&payload, "raiz"),
                &Sistema,
                &mapa_forja(payload.get("forja")),
            ) {
                Ok(lineas) => responder(json!({"ok": true, "lineas": lineas})),
                Err(e) => rechazo(format!("{e:#}")),
            }
        }
        "status.diferencias" => responder(status_puente::diferencias(
            &GitCli,
            Path::new(&cadena(&payload, "gestion")),
            &Sistema,
            &mapa_forja(payload.get("forja")),
        )),
        "status.filas" => responder(status_puente::filas(
            Path::new(&cadena(&payload, "gestion")),
            opt_cadena(&payload, "ticket").as_deref(),
            match opt_cadena(&payload, "archivo").as_deref() {
                Some(a) if !a.is_empty() => a,
                _ => "STATUS.md",
            },
        )),
        "status.hay_status" => responder(json!({"ok": true, "hay": !archivo::tableros(
            Path::new(&cadena(&payload, "gestion"))
        )
        .is_empty()})),
        "status.reportado" => responder(status_puente::reportado(
            Path::new(&cadena(&payload, "gestion")),
            &cadena(&payload, "ticket"),
        )),
        "status.partes" => responder(status_puente::partes(
            Path::new(&cadena(&payload, "gestion")),
            &cadena(&payload, "ticket"),
        )),
        "status.en_main" => responder(status_puente::en_main(
            &GitCli,
            payload.get("datos").unwrap_or(&Value::Null),
        )),
        "status.sincronizar" => {
            match status_puente::sincronizar(
                &GitCli,
                &sistema,
                &sistema,
                Path::new(&cadena(&payload, "gestion")),
                opt_cadena(&payload, "hoy").as_deref(),
            ) {
                Ok(v) => {
                    let mut v = v;
                    v["ok"] = json!(true);
                    responder(v)
                }
                Err(e) => {
                    eprintln!("relay status: {e:#}");
                    1
                }
            }
        }
        "status.archivar_filas" => responder(status_puente::archivar_filas(
            Path::new(&cadena(&payload, "ruta")),
            &payload
                .get("lineas")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        )),
        "status.frenar" => {
            match status_freno::frenar(
                &GitCli,
                &sistema,
                &cadena(&payload, "project"),
                &cadena(&payload, "head"),
                &cadena(&payload, "root"),
                match opt_cadena(&payload, "main_ref").as_deref() {
                    Some(m) if !m.is_empty() => m,
                    _ => "origin/main",
                },
                opt_cadena(&payload, "estado_ok").as_deref(),
            ) {
                Ok((estado, nota, retrocedidos)) => responder(
                    json!({"ok": true, "estado": estado, "nota": nota, "retrocedidos": retrocedidos}),
                ),
                Err(e) => {
                    eprintln!("relay status: {e:#}");
                    1
                }
            }
        }
        _ => {
            eprintln!("relay status: op desconocida: {op}");
            1
        }
    }
}

fn entrega_de(v: &Value) -> status::Entrega {
    status_puente::entrega_de(v)
}

fn lado_de(v: Option<&Value>) -> Option<status::FalloLado> {
    status_puente::lado_de(v)
}

/// Caller-gathered merged-PR reasons (`cierre_pr.razon` per ticket).
fn mapa_forja(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}
