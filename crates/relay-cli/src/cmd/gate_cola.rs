//! `relay gate_cola --payload-json` (RUST-42): bridge mode for the merge queue.
//!
//! Receives the bridge payload from Python and returns the decided JSON on
//! stdout. Same signature as `gate --payload-json` (RUST-41): the flat mode
//! only adds one JSON entry for the bridges, no logic in Python. File locks,
//! spawning, clocks and thresholds stay caller-side: every op here is pure
//! over the rows it receives, except the `fusion.*` ops that run the `git`
//! CLI through `relay-git` (D4) and return typed errors the bridge raises.
#![forbid(unsafe_code)]

use relay_gate::{cola, cola_estado, cola_io, cola_reintento, drenar, evidencia};
use serde_json::{json, Value};

fn uso() -> i32 {
    eprintln!("uso: relay gate_cola --payload-json {{\"op\":OP, ...}}");
    2
}

pub(crate) fn texto(valor: Option<&Value>) -> Option<String> {
    valor.and_then(Value::as_str).map(str::to_string)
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

fn filas_de(payload: &Value) -> Result<Vec<cola::Entrada>, String> {
    serde_json::from_value(payload.get("rows").cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("rows: {e}"))
}

pub(crate) fn responder(salida: Value) -> i32 {
    println!(
        "{}",
        serde_json::to_string(&salida).unwrap_or_else(|_| "{}".to_string())
    );
    0
}

pub(crate) fn fallar(motivo: String) -> i32 {
    eprintln!("relay gate_cola: {motivo}");
    1
}

fn filas_verdes(payload: &Value) -> Result<Vec<evidencia::FilaJuez>, String> {
    let mut filas: Vec<evidencia::FilaJuez> =
        serde_json::from_value(payload.get("filas").cloned().unwrap_or(Value::Null))
            .map_err(|e| format!("filas: {e}"))?;
    // The caller judges each row with the single judge (already native) and
    // passes the verdicts alongside: the fold never re-judges rows.
    if let Some(verdes) = payload.get("verdes").and_then(Value::as_array) {
        for (fila, verde) in filas.iter_mut().zip(verdes.iter()) {
            if let Some(v) = verde.as_bool() {
                fila.verde = v;
            }
        }
    }
    Ok(filas)
}

/// File mode (GATE-QUEUE-IO-NATIVE): with `gestion` instead of `rows`, the
/// binary takes the queue lock, reads, decides and rewrites the file itself.
/// `None` for an op without a file mode.
fn en_archivo(op: &str, gestion: &std::path::Path, payload: &Value) -> Option<i32> {
    let ahora = texto(payload.get("ahora_iso")).unwrap_or_default();
    let salida = match op {
        "cola.enqueue" => {
            let nuevo: cola::Nuevo = match serde_json::from_value(
                payload.get("nuevo").cloned().unwrap_or(Value::Null),
            ) {
                Ok(n) => n,
                Err(e) => return Some(fallar(format!("nuevo: {e}"))),
            };
            cola_io::enqueue(gestion, nuevo, &ahora).map(
                |hecha| json!({"fila": hecha.fila, "dueno_reemplazado": hecha.dueno_reemplazado}),
            )
        }
        "cola.withdraw" => {
            let root = texto(payload.get("root"));
            let request = texto(payload.get("request_id")).unwrap_or_default();
            cola_io::withdraw(gestion, root.as_deref(), &request)
                .map(|hecho| json!({"ids": hecho.ids, "duenos": hecho.duenos}))
        }
        "cola.wait" => {
            let id = texto(payload.get("id")).unwrap_or_default();
            let main = texto(payload.get("main_sha")).unwrap_or_default();
            let tests = cadena_lista(payload.get("tests"));
            cola_io::wait(gestion, &id, &main, tests, &ahora).map(|hecho| json!({"marcada": hecho}))
        }
        "cola.claim" => {
            // DROP-MERGED-PRS: a PR merged or closed outside the queue
            // leaves it before anything is claimed.
            if let Err(e) = cola_io::purge_closed_prs(gestion, &pr_abierta) {
                eprintln!("relay gate_cola: purga de PRs cerradas: {e}");
            }
            let numero = |k: &str| payload.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
            let primero = payload.get("entregas_primero").and_then(Value::as_bool) == Some(true);
            let drenador = payload.get("drenador").and_then(Value::as_i64).unwrap_or(0);
            cola_io::claim(
                gestion,
                numero("concurrencia"),
                numero("carril"),
                primero,
                drenador,
            )
            .map(|fila| json!({"fila": fila}))
        }
        "cola.record_verdict" => {
            let id = texto(payload.get("id")).unwrap_or_default();
            let estado = texto(payload.get("estado")).unwrap_or_default();
            let detalle = texto(payload.get("detalle")).unwrap_or_default();
            let ts = payload.get("ts").and_then(Value::as_f64).unwrap_or(0.0);
            cola_io::record_verdict(gestion, &id, &estado, &detalle, ts)
                .map(|hecho| json!({"anotado": hecho}))
        }
        "cola.reintentar" => {
            let pedido: cola::Entrada =
                match serde_json::from_value(payload.get("pedido").cloned().unwrap_or(Value::Null))
                {
                    Ok(p) => p,
                    Err(e) => return Some(fallar(format!("pedido: {e}"))),
                };
            let ahora_ts = payload
                .get("ahora_ts")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            cola_reintento::reintentar(gestion, &pedido, ahora_ts, &ahora)
                .map(|fila| json!({"fila": fila}))
        }
        "cola.cosechar" => cola_io::cosechar(gestion).map(|hechos| json!({"cosechados": hechos})),
        _ => return None,
    };
    Some(match salida {
        Ok(valor) => responder(valor),
        Err(relay_gate::Error::Payload(m)) => responder(json!({"error": "Payload", "mensaje": m})),
        Err(e) => fallar(e.to_string()),
    })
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
            eprintln!("relay gate_cola: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(Value::as_str).unwrap_or("");
    if let Some(gestion) = payload.get("gestion").and_then(Value::as_str) {
        if let Some(codigo) = en_archivo(op, std::path::Path::new(gestion), &payload) {
            return codigo;
        }
    }
    match op {
        "cola.enqueue" => {
            let mut rows = match filas_de(&payload) {
                Ok(r) => r,
                Err(e) => return fallar(e),
            };
            let nuevo: cola::Nuevo = match serde_json::from_value(
                payload.get("nuevo").cloned().unwrap_or(Value::Null),
            ) {
                Ok(n) => n,
                Err(e) => return fallar(format!("nuevo: {e}")),
            };
            match cola::encolar(&mut rows, nuevo) {
                Ok(salida) => responder(
                    json!({"indice": salida.indice, "reemplazo": salida.reemplazo, "rows": rows}),
                ),
                Err(e) => responder(json!({"error": "Payload", "mensaje": e.to_string()})),
            }
        }
        "cola.claim" => {
            let mut rows = match filas_de(&payload) {
                Ok(r) => r,
                Err(e) => return fallar(e),
            };
            let orden = cadena_lista(payload.get("orden"));
            let concurrencia = payload
                .get("concurrencia")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let carril = payload.get("carril").and_then(Value::as_u64).unwrap_or(0) as usize;
            let indice = cola::reclamar(&mut rows, &orden, concurrencia, carril);
            responder(json!({"indice": indice, "rows": rows}))
        }
        "cola.finish" => {
            let mut rows = match filas_de(&payload) {
                Ok(r) => r,
                Err(e) => return fallar(e),
            };
            let id = texto(payload.get("id")).unwrap_or_default();
            let estado = texto(payload.get("estado")).unwrap_or_default();
            let detalle = texto(payload.get("detalle"));
            let inicio = payload
                .get("inicio_ts")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let indice = cola_estado::terminar(&mut rows, &id, &estado, detalle, inicio);
            responder(json!({"indice": indice, "rows": rows}))
        }
        "cola.wait" => {
            let mut rows = match filas_de(&payload) {
                Ok(r) => r,
                Err(e) => return fallar(e),
            };
            let id = texto(payload.get("id")).unwrap_or_default();
            let main = texto(payload.get("main_sha")).unwrap_or_default();
            let tests = cadena_lista(payload.get("tests"));
            let indice = cola_estado::esperar(&mut rows, &id, &main, tests);
            responder(json!({"indice": indice, "rows": rows}))
        }
        "cola.withdraw" => {
            let mut rows = match filas_de(&payload) {
                Ok(r) => r,
                Err(e) => return fallar(e),
            };
            let root = texto(payload.get("root"));
            let request = texto(payload.get("request_id")).unwrap_or_default();
            let ids = cola_estado::retirar(&mut rows, root.as_deref(), &request);
            responder(json!({"ids": ids, "rows": rows}))
        }
        "cola.relocate" => {
            let mut rows = match filas_de(&payload) {
                Ok(r) => r,
                Err(e) => return fallar(e),
            };
            let id = texto(payload.get("id")).unwrap_or_default();
            let head = texto(payload.get("head")).unwrap_or_default();
            let base = texto(payload.get("base")).unwrap_or_default();
            let indice = cola_estado::reubicar(&mut rows, &id, &head, &base);
            responder(json!({"indice": indice, "rows": rows}))
        }
        "cola.record_verdict" => {
            let mut rows = match filas_de(&payload) {
                Ok(r) => r,
                Err(e) => return fallar(e),
            };
            let id = texto(payload.get("id")).unwrap_or_default();
            let estado = texto(payload.get("estado")).unwrap_or_default();
            let detalle = texto(payload.get("detalle")).unwrap_or_default();
            let ts = payload.get("ts").and_then(Value::as_f64).unwrap_or(0.0);
            let indice = cola_estado::anotar_veredicto(&mut rows, &id, &estado, &detalle, ts);
            responder(json!({"indice": indice, "rows": rows}))
        }
        "cola.invariant" => {
            let rows = match filas_de(&payload) {
                Ok(r) => r,
                Err(e) => return fallar(e),
            };
            responder(json!({"holds": cola_estado::invariante_i4(&rows)}))
        }
        "cola.verdict_of" => {
            let fila: cola::Entrada =
                match serde_json::from_value(payload.get("fila").cloned().unwrap_or(Value::Null)) {
                    Ok(f) => f,
                    Err(e) => return fallar(format!("fila: {e}")),
                };
            let inicio = payload
                .get("inicio_ts")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            match cola::veredicto_de(&fila, inicio) {
                Some((estado, detalle)) => responder(json!({"estado": estado, "detalle": detalle})),
                None => responder(json!({"none": true})),
            }
        }
        "cola.default_order" => {
            let rows = match filas_de(&payload) {
                Ok(r) => r,
                Err(e) => return fallar(e),
            };
            responder(json!({"orden": cola::orden_por_defecto(&rows)}))
        }
        "drenar.is_fondo" => {
            let argv0 = texto(payload.get("argv0")).unwrap_or_default();
            let resto = cadena_lista(payload.get("resto"));
            responder(json!({"fondo": drenar::es_fondo(&argv0, &resto)}))
        }
        "drenar.child_head" => {
            let salida = drenar::cabeza_hijo(
                texto(payload.get("importada")).as_deref(),
                texto(payload.get("instalada")).as_deref(),
                payload
                    .get("ajena")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            );
            responder(json!({"sha": salida}))
        }
        "drenar.should_relay" => responder(json!({"relevar": drenar::debe_relevar(
            texto(payload.get("vieja")).as_deref(),
            texto(payload.get("actual")).as_deref(),
            payload.get("ajena").and_then(Value::as_bool).unwrap_or(false),
        )})),
        "drenar.normalize_concurrency" => {
            let valor = payload.get("valor").and_then(Value::as_i64);
            let defecto = payload.get("defecto").and_then(Value::as_i64).unwrap_or(1);
            responder(json!({"cupo": drenar::normaliza_concurrencia(valor, defecto)}))
        }
        "suite.is_complete" => {
            let argv = cadena_lista(payload.get("argv"));
            let comando = texto(payload.get("comando")).unwrap_or_default();
            let inventario = cadena_lista(payload.get("inventario"));
            responder(json!({"completa": drenar::es_suite_completa(&argv, &comando, &inventario)}))
        }
        "suite.claim_turn" => {
            let argv = cadena_lista(payload.get("argv"));
            let comando = texto(payload.get("comando")).unwrap_or_default();
            let inventario = cadena_lista(payload.get("inventario"));
            let marca = payload
                .get("marca")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            responder(json!({"turno": drenar::reclamar_turno(&argv, &comando, &inventario, marca)}))
        }
        "evidencia.real_red" => {
            let fila: evidencia::FilaJuez =
                match serde_json::from_value(payload.get("fila").cloned().unwrap_or(Value::Null)) {
                    Ok(f) => f,
                    Err(e) => return fallar(format!("fila: {e}")),
                };
            responder(json!({"roja": evidencia::rojo_real(&fila)}))
        }
        "evidencia.has_evidence" => {
            let filas = match filas_verdes(&payload) {
                Ok(f) => f,
                Err(e) => return fallar(e),
            };
            let arbol = texto(payload.get("arbol")).unwrap_or_default();
            responder(json!({"tiene": evidencia::tiene_evidencia(&filas, &arbol)}))
        }
        "evidencia.current_green" => {
            let filas = match filas_verdes(&payload) {
                Ok(f) => f,
                Err(e) => return fallar(e),
            };
            let arbol = texto(payload.get("arbol")).unwrap_or_default();
            let nivel = texto(payload.get("nivel")).unwrap_or("seleccion".to_string());
            responder(json!({"fila": evidencia::verde_vigente(&filas, &arbol, &nivel)}))
        }
        "evidencia.failures_in" => {
            let filas = match filas_verdes(&payload) {
                Ok(f) => f,
                Err(e) => return fallar(e),
            };
            let arbol = texto(payload.get("arbol")).unwrap_or_default();
            responder(json!({"fallos": evidencia::fallos_en(&filas, &arbol)}))
        }
        "evidencia.classify" => {
            let fila: Option<evidencia::FilaJuez> = match payload.get("fila") {
                Some(Value::Null) | None => None,
                Some(v) => match serde_json::from_value(v.clone()) {
                    Ok(f) => f,
                    Err(e) => return fallar(format!("fila: {e}")),
                },
            };
            let estado = texto(payload.get("estado")).unwrap_or_default();
            let fallos = cadena_lista(payload.get("fallos_main"));
            let salida = evidencia::clasificar(&estado, fila.as_ref(), &fallos);
            responder(json!({"base_roja": salida.base_roja, "avisar_dueno": salida.avisar_dueno}))
        }
        "evidencia.for_book" => {
            let avisos: Option<Vec<String>> = match payload.get("avisos") {
                Some(Value::Null) | None => None,
                Some(v) => match serde_json::from_value(v.clone()) {
                    Ok(a) => a,
                    Err(e) => return fallar(format!("avisos: {e}")),
                },
            };
            let tope = payload.get("tope").and_then(Value::as_u64).unwrap_or(0) as usize;
            responder(json!({"avisos": evidencia::para_libro(avisos, tope)}))
        }
        "evidencia.book_row" => {
            let fila = payload.get("fila").cloned().unwrap_or(Value::Null);
            let tope = payload.get("tope").and_then(Value::as_u64).unwrap_or(0) as usize;
            responder(json!({"fila": evidencia::fila_para_libro(&fila, tope)}))
        }
        "fusion.message" | "fusion.same" | "fusion.temporal" | "fusion.build"
        | "fusion.bring_main" | "origin.owner" => super::gate_cola_git::despachar(op, &payload),
        _ => {
            eprintln!("relay gate_cola: op desconocida ({op})");
            2
        }
    }
}

/// `Some(true)` while GitHub reports the PR open, `Some(false)` once merged
/// or closed, `None` when `gh` cannot tell (doubt keeps the row).
fn pr_abierta(proyecto: &str, pr: u64) -> Option<bool> {
    use relay_core::GitHub;
    let crudo = relay_git::GhCli
        .api(proyecto, &format!("repos/{{owner}}/{{repo}}/pulls/{pr}"))
        .ok()?;
    let valor: Value = serde_json::from_str(&crudo).ok()?;
    match valor.get("state").and_then(Value::as_str)? {
        "open" => Some(true),
        "closed" => Some(false),
        _ => None,
    }
}
