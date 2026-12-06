//! `relay status --payload-json` (RUST-70): the projection bridge back-end.
//!
//! Serves the pure composition of `scripts/board/pending.py`: the Python
//! bridge gathers launchables, open deliveries, gate rows and focus plans;
//! the item composition and every text block live here.
#![forbid(unsafe_code)]

use super::puente_json::{cadena, lista_cadenas, responder, uso};
use relay_board::pendientes;
use serde_json::{json, Value};

/// Serves one projection bridge operation; the decided JSON goes to stdout.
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
    match op {
        "pendientes.lineas" => {
            let items: Vec<(String, String)> = payload
                .get("items")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|p| (cadena(p, "texto"), cadena(p, "etiqueta")))
                        .collect()
                })
                .unwrap_or_default();
            let quietas: Vec<Vec<String>> = payload
                .get("quietas")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|q| lista_cadenas(Some(q))).collect())
                .unwrap_or_default();
            responder(
                json!({"ok": true, "lineas": pendientes::lineas_oportunidades(&items, &quietas)}),
            )
        }
        "pendientes.recorta" => {
            let tope = payload.get("tope").and_then(Value::as_u64).unwrap_or(2048) as usize;
            responder(
                json!({"ok": true, "texto": pendientes::recorta(&cadena(&payload, "texto"), tope)}),
            )
        }
        "pendientes.cola_gates" => {
            let pedidos: Vec<pendientes::PedidoCola> = payload
                .get("pedidos")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(pedido_cola_de).collect())
                .unwrap_or_default();
            let gestion = payload
                .get("gestion")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let ahora = payload.get("ahora").and_then(Value::as_f64).unwrap_or(0.0);
            responder(
                json!({"ok": true, "lineas": pendientes::cola_gates(&pedidos, gestion, ahora)}),
            )
        }
        "pendientes.oportunidades" => {
            let lanz: Vec<pendientes::Lanzable> = payload
                .get("lanz")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|l| pendientes::Lanzable {
                            ticket: cadena(l, "ticket"),
                            pm: cadena(l, "pm"),
                            motivo: l.get("motivo").and_then(Value::as_str).map(str::to_string),
                            linea: l.get("linea").and_then(Value::as_str).map(str::to_string),
                            epic: cadena(l, "epic"),
                            archivos: lista_cadenas(l.get("archivos")),
                            orden_drop: cadena(l, "orden_drop"),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let firmas: Vec<pendientes::Firma> = payload
                .get("firmas")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|f| pendientes::Firma {
                            texto: cadena(f, "texto"),
                            etiqueta: cadena(f, "etiqueta"),
                            pm: cadena(f, "pm"),
                            objeto: cadena(f, "objeto"),
                            head: cadena(f, "head"),
                            omitir: f.get("omitir").and_then(Value::as_bool).unwrap_or(false),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let vigilados: Vec<pendientes::Vigilado> = payload
                .get("vigilados")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|v| pendientes::Vigilado {
                            ticket: cadena(v, "ticket"),
                            epic: cadena(v, "epic"),
                            hash_actual: cadena(v, "hash_actual"),
                            hash_reg: cadena(v, "hash_reg"),
                            previo_po: v.get("previo_po").and_then(Value::as_bool).unwrap_or(false),
                            previo_tecnico: v
                                .get("previo_tecnico")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            quieto: v.get("quieto").and_then(Value::as_f64).unwrap_or(0.0),
                            asistente: cadena(v, "asistente"),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let trabas: Vec<pendientes::Traba> = payload
                .get("trabas")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|t| pendientes::Traba {
                            ticket: cadena(t, "ticket"),
                            epic: cadena(t, "epic"),
                            dep: cadena(t, "dep"),
                            estados_dep: lista_cadenas(t.get("estados_dep")),
                            en_tablero: t
                                .get("en_tablero")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            cerrada: t.get("cerrada").and_then(Value::as_bool).unwrap_or(false),
                            resto_deps: lista_cadenas(t.get("resto_deps")),
                            gestion: cadena(t, "gestion"),
                            orden_drop: cadena(t, "orden_drop"),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let got = pendientes::oportunidades(
                &cadena(&payload, "root"),
                &lanz,
                &firmas,
                &vigilados,
                &trabas,
            );
            responder(json!({"ok": true,
                "items": got.items.iter().map(|(t, e)| json!({"texto": t, "etiqueta": e})).collect::<Vec<_>>(),
                "rutas": got.rutas.iter().map(|r| json!({"clave": r.clave, "pm": r.pm, "objeto": r.objeto, "head": r.head, "categoria": r.categoria})).collect::<Vec<_>>(),
            }))
        }
        "pendientes.pm" => {
            let mias: Vec<pendientes::FilaPm> = payload
                .get("mias")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|f| pendientes::FilaPm {
                            ticket: cadena(f, "ticket"),
                            archivos: lista_cadenas(f.get("archivos")),
                            motivo: f.get("motivo").and_then(Value::as_str).map(str::to_string),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let abiertas: Vec<pendientes::EntregaPm> = payload
                .get("abiertas")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|e| pendientes::EntregaPm {
                            pid: cadena(e, "pid"),
                            estado: cadena(e, "estado"),
                            ticket: cadena(e, "ticket"),
                            linea: cadena(e, "linea"),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let no_leidos: Vec<pendientes::NoLeido> = payload
                .get("no_leidos")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|m| pendientes::NoLeido {
                            id: cadena(m, "id"),
                            remitente: cadena(m, "remitente"),
                            texto: cadena(m, "texto"),
                        })
                        .collect()
                })
                .unwrap_or_default();
            responder(json!({"ok": true, "lineas": pendientes::pm_lineas(
                &cadena(&payload, "buzon"), &mias, &abiertas, &no_leidos)}))
        }
        "pendientes.linea_plan" => responder(json!({"ok": true, "linea": pendientes::linea_plan(
            &cadena(&payload, "nombre"),
            payload.get("main").and_then(Value::as_u64).unwrap_or(0) as usize,
            payload.get("total").and_then(Value::as_u64).unwrap_or(0) as usize,
            payload.get("sigue").and_then(Value::as_str),
            &cadena(&payload, "motivo"),
        )})),
        "pendientes.corte" => responder(json!({"ok": true, "corte": pendientes::corte(
            payload.get("corte_raw").and_then(Value::as_str),
            &cadena(&payload, "hoy"),
        )})),
        _ => {
            eprintln!("relay status: op desconocida: {op}");
            1
        }
    }
}

fn pedido_cola_de(v: &Value) -> pendientes::PedidoCola {
    pendientes::PedidoCola {
        id: cadena(v, "id"),
        tipo: cadena(v, "tipo"),
        clase: v.get("clase").and_then(Value::as_str).map(str::to_string),
        quien: v.get("quien").and_then(Value::as_str).map(str::to_string),
        estado: cadena(v, "estado"),
        encolado_ts: v.get("encolado_ts").and_then(Value::as_f64),
        encolado: v
            .get("encolado")
            .and_then(Value::as_str)
            .map(str::to_string),
        pr: v.get("pr").and_then(Value::as_u64),
        ticket: v.get("ticket").and_then(Value::as_str).map(str::to_string),
        seq: v.get("seq").and_then(Value::as_i64),
    }
}
