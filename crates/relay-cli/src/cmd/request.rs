//! `relay request transition|show` (RUST-20): client of the event log.
//!
//! `transition --id ID --a EVENT [--data JSON] [--expected JSON]` builds the
//! `Evento`, records it and prints the new projection. `--expected` keeps the
//! semantics of Python's `_esperado`: if the projection changed, it fails with
//! the same message and writes nothing.

use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_core::estado::Pedido;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};
use std::path::{Path, PathBuf};

fn usage() -> i32 {
    eprintln!(
        "usage: relay request transition --id ID --a EVENT [--data JSON] \
         [--expected JSON] [--actor NAME] [--origin KEY] [--inbox DIR]"
    );
    2
}

fn inbox_root(args: &[String]) -> PathBuf {
    let mut flag: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--inbox" && i + 1 < args.len() {
            flag = Some(&args[i + 1]);
        }
        i += 1;
    }
    if let Some(dir) = flag {
        return relay_core::inbox::resolve_inbox(Path::new(dir));
    }
    let sistema = Sistema;
    if let Some(dir) = sistema.var("RELAY_INBOX") {
        return relay_core::inbox::resolve_inbox(Path::new(&dir));
    }
    relay_core::inbox::resolve_inbox(
        &std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    )
}

fn text_field(
    data: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<String, String> {
    data.get(field)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("--data is missing {field:?} (event {field} is required)"))
}

fn convert<T>(
    text: &str,
    field: &str,
    f: impl Fn(String) -> Result<T, String>,
) -> Result<T, String> {
    f(text.to_string()).map_err(|e| format!("{field} invalid: {e}"))
}

/// Builds the `Evento` from `--a` (variant name) and `--data`.
fn build_event(
    name: &str,
    id: &PedidoId,
    data: &serde_json::Map<String, serde_json::Value>,
    actor: &Actor,
    at: &Instante,
) -> Result<Evento, String> {
    let pedido = id.clone();
    let actor = actor.clone();
    let at = at.clone();
    match name {
        "Lanzado" => Ok(Evento::Lanzado {
            pedido,
            intento: convert(text_field(data, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            base: convert(text_field(data, "base")?.as_str(), "base", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            rama: text_field(data, "rama")?,
            actor,
            en: at,
        }),
        "Arrancado" => Ok(Evento::Arrancado {
            pedido,
            intento: convert(text_field(data, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            sesion: convert(text_field(data, "sesion")?.as_str(), "sesion", |v| {
                SesionId::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en: at,
        }),
        "Entregado" => Ok(Evento::Entregado {
            pedido,
            intento: convert(text_field(data, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            head: convert(text_field(data, "head")?.as_str(), "head", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en: at,
        }),
        "ARevision" => Ok(Evento::ARevision {
            pedido,
            arbol: convert(text_field(data, "arbol")?.as_str(), "arbol", |v| {
                ArbolId::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en: at,
        }),
        "PrAbierta" => {
            let crudo = data
                .get("pr")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "--data is missing a numeric \"pr\"".to_string())?;
            Ok(Evento::PrAbierta {
                pedido,
                pr: NumeroPr::nuevo(crudo).map_err(|e| format!("pr invalid: {e}"))?,
                head: convert(text_field(data, "head")?.as_str(), "head", |v| {
                    Sha::nuevo(v).map_err(|e| e.to_string())
                })?,
                actor,
                en: at,
            })
        }
        "Firmada" => Ok(Evento::Firmada {
            pedido,
            head: convert(text_field(data, "head")?.as_str(), "head", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en: at,
        }),
        "EncoladaMerge" => Ok(Evento::EncoladaMerge {
            pedido,
            actor,
            en: at,
        }),
        "Mergeada" => Ok(Evento::Mergeada {
            pedido,
            actor,
            en: at,
        }),
        "Cerrado" => Ok(Evento::Cerrado {
            pedido,
            actor,
            en: at,
        }),
        "Detenido" => Ok(Evento::Detenido {
            pedido,
            motivo: text_field(data, "motivo")?,
            actor,
            en: at,
        }),
        "Caido" => Ok(Evento::Caido {
            pedido,
            intento: convert(text_field(data, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            motivo: text_field(data, "motivo")?,
            actor,
            en: at,
        }),
        "Devuelto" => Ok(Evento::Devuelto {
            pedido,
            motivo: text_field(data, "motivo")?,
            actor,
            en: at,
        }),
        "Descartado" => Ok(Evento::Descartado {
            pedido,
            motivo: text_field(data, "motivo")?,
            actor,
            en: at,
        }),
        "Reintentado" => Ok(Evento::Reintentado {
            pedido,
            intento: convert(text_field(data, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            base: convert(text_field(data, "base")?.as_str(), "base", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en: at,
        }),
        otro => Err(format!(
            "unknown event: {otro:?} (Lanzado, Arrancado, Entregado, ARevision, \
             PrAbierta, Firmada, EncoladaMerge, Mergeada, Cerrado, Detenido, Caido, \
             Devuelto, Descartado, Reintentado)"
        )),
    }
}

fn take(flag: &str, args: &[String]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag && i + 1 < args.len() {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
}

/// `relay request transition ...`: 0 on record, 1 on failure, 2 on misuse.
pub fn transition(args: &[String]) -> i32 {
    let Some(raw_id) = take("--id", args) else {
        return usage();
    };
    let Some(name) = take("--a", args) else {
        return usage();
    };
    let id = match PedidoId::nuevo(raw_id) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("relay request transition: invalid id ({e})");
            return 1;
        }
    };
    let data: serde_json::Value = match take("--datos", args) {
        None => serde_json::Value::Object(Default::default()),
        Some(text) => match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("relay request transition: --data is not JSON ({e})");
                return 1;
            }
        },
    };
    let map = match data.as_object() {
        Some(map) => map.clone(),
        None => {
            eprintln!("relay request transition: --data must be a JSON object");
            return 1;
        }
    };
    let expected: Option<Pedido> = match take("--esperado", args) {
        None => None,
        Some(text) => match serde_json::from_str(&text) {
            Ok(pedido) => Some(pedido),
            Err(e) => {
                eprintln!("relay request transition: --expected is not a request ({e})");
                return 1;
            }
        },
    };
    let sistema = Sistema;
    let actor = match Actor::nuevo(
        take("--actor", args)
            .or_else(|| sistema.var("RELAY_ACTOR"))
            .unwrap_or_else(|| "relay-cli".to_string()),
    ) {
        Ok(actor) => actor,
        Err(e) => {
            eprintln!("relay request transition: invalid actor ({e})");
            return 1;
        }
    };
    let at = sistema.ahora();
    let evento = match build_event(&name, &id, &map, &actor, &at) {
        Ok(evento) => evento,
        Err(e) => {
            eprintln!("relay request transition: {e}");
            return 1;
        }
    };
    let ruta = relay_log::ruta_db(&inbox_root(args));
    let mut base = match relay_log::conectar(&ruta) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay request transition: no database ({e})");
            return 1;
        }
    };
    // Genesis: without a projection, the first `Lanzado` seeds it with the
    // ticket from `--data` (or the id, if that is a valid ticket).
    match relay_log::leer(&base, &id) {
        Ok(Some(_)) => {}
        Ok(None) => {
            if !matches!(evento, Evento::Lanzado { .. }) {
                eprintln!("relay request transition: unknown request {}", id.as_str());
                return 1;
            }
            let ticket_raw = map
                .get("ticket")
                .and_then(|v| v.as_str())
                .unwrap_or(id.as_str())
                .to_string();
            let ticket = match Ticket::nuevo(ticket_raw) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("relay request transition: invalid ticket ({e})");
                    return 1;
                }
            };
            let rama = match &evento {
                Evento::Lanzado { rama, .. } => rama.clone(),
                _ => return usage(),
            };
            let semilla = Pedido::nuevo(id.clone(), ticket, rama);
            let tx = match base.transaction() {
                Ok(tx) => tx,
                Err(e) => {
                    eprintln!("relay request transition: no database ({e})");
                    return 1;
                }
            };
            if let Err(e) = relay_log::sembrar(&tx, &semilla, at.as_str()) {
                eprintln!("relay request transition: no database ({e})");
                return 1;
            }
            if let Err(e) = tx.commit() {
                eprintln!("relay request transition: no database ({e})");
                return 1;
            }
        }
        Err(e) => {
            eprintln!("relay request transition: no database ({e})");
            return 1;
        }
    }
    let origin = take("--origen", args).unwrap_or_else(|| {
        let siguiente: i64 = base
            .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |f| {
                f.get(0)
            })
            .unwrap_or(1);
        format!("relay-cli-{siguiente}")
    });
    match relay_log::registrar(&mut base, &evento, &origin, expected.as_ref()) {
        Ok(transicion) => match serde_json::to_string(transicion.nuevo_pedido()) {
            Ok(text) => {
                println!("{text}");
                0
            }
            Err(e) => {
                eprintln!("relay request transition: cannot serialize ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("relay request transition: {e}");
            1
        }
    }
}

/// `relay request close --payload-json ...`: bridge mode (RUST-64).
///
/// Pure close decisions and the branch-guard verdicts over caller-gathered
/// facts. Business rejections come back as data (`rechazo` / `ok: false`),
/// so the Python bridge raises the exact Spanish recipe; process failure
/// (exit 1) is only for a malformed payload. Effects (`retirar`, the event)
/// stay behind their seams until RUST-65/68.
pub fn close(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        eprintln!("uso: relay request close --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let Some(crudo) = args.get(indice + 1) else {
        eprintln!("uso: relay request close --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let payload: serde_json::Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay request close: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(|v| v.as_str()).unwrap_or("");
    match op {
        "close.decidir_legado" => {
            let estado = payload.get("estado").and_then(|v| v.as_str()).unwrap_or("");
            let integrado = payload
                .get("integrado_en_main")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match relay_request::close::decidir_legado(estado, integrado) {
                Ok(relay_request::close::Accion::Nada) => {
                    responder_json(serde_json::json!({"accion": "nada"}))
                }
                Ok(relay_request::close::Accion::Cerrar) => {
                    responder_json(serde_json::json!({"accion": "cerrar"}))
                }
                Err(e) => responder_json(
                    serde_json::json!({"accion": "rechazo", "motivo": e.to_string()}),
                ),
            }
        }
        "close.verificar_cierre" => {
            let verificado = payload.get("verificado").and_then(|v| v.as_str());
            let sha = payload.get("sha").and_then(|v| v.as_str()).unwrap_or("");
            let en_main = payload
                .get("en_main")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match relay_request::close::verificar_cierre(verificado, sha, en_main) {
                Ok(()) => responder_json(serde_json::json!({"ok": true})),
                Err(e) => {
                    responder_json(serde_json::json!({"ok": false, "mensaje": e.to_string()}))
                }
            }
        }
        "close.sello" => {
            let cuadro = relay_request::close::Cuadro {
                tip_en_main: payload
                    .get("tip_en_main")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                existe_dir: payload
                    .get("existe_dir")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                cabeza_es_tip: payload
                    .get("cabeza_es_tip")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                tiene_preview: payload
                    .get("tiene_preview")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                tiene_pr: payload
                    .get("tiene_pr")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                sha: payload
                    .get("sha")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            };
            responder_json(
                serde_json::json!({"sello": relay_request::close::sello_cierre(&cuadro)}),
            )
        }
        _ => {
            eprintln!("relay request close: op desconocida: {op}");
            1
        }
    }
}

/// `relay request line --payload-json {"op":OP,...}`: line readers for the
/// Python bridge (RUST-66 3a/2, temporary until tramo 3 closes).
///
/// - `line.en_main {project, branch, base}` → `{"en_main": null|""|sha}`
/// - `line.abiertas {root}` → `{"lineas": [record, ...]}`
/// - `line.abrir {root, nombre, pm, project, base, alta}` → `{"linea": record, "nueva": bool}`
/// - `line.destino {root, nombre}` → `{"linea": record|null}`
/// - `line.pr_congela` / `line.pr_abierta {root, nombre}` → `{"pr": n|null}`
pub fn line(args: &[String]) -> i32 {
    let Some(crudo) = args
        .iter()
        .position(|a| a == "--payload-json")
        .and_then(|i| args.get(i + 1))
    else {
        eprintln!("uso: relay request line --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let payload: serde_json::Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay request line: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let texto = |k: &str| payload.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let git = relay_request::lineas::GitCliLinea;
    match texto("op") {
        "line.en_main" => responder_json(serde_json::json!({
            "en_main": relay_request::lineas::linea_en_main(
                texto("project"),
                texto("branch"),
                payload.get("base").and_then(|v| v.as_str()),
                &git,
            )
        })),
        "line.abiertas" => responder_json(serde_json::json!({
            "lineas": relay_request::lineas::abiertas(std::path::Path::new(texto("root")), &git)
        })),
        "line.pr_congela" => responder_json(serde_json::json!({
            "pr": relay_request::lineas::pr_de_linea(std::path::Path::new(texto("root")), texto("nombre"))
        })),
        "line.pr_abierta" => responder_json(serde_json::json!({
            "pr": relay_request::lineas::pr_abierta_de_linea(std::path::Path::new(texto("root")), texto("nombre"))
        })),
        "line.registro_activo" => responder_json(serde_json::json!({
            "activo": relay_request::lineas::registro_vivo(std::path::Path::new(texto("root")), texto("nombre"), &git)
        })),
        "line.abrir" => responder_resultado(relay_request::lineas_abrir::abrir(
            std::path::Path::new(texto("root")),
            texto("nombre"),
            texto("pm"),
            texto("project"),
            texto("base"),
            texto("alta"),
        )),
        "line.exigir_limpia" => responder_resultado(relay_request::lineas_limpia::exigir_limpia(
            std::path::Path::new(texto("root")),
            texto("nombre"),
        )),
        "line.destino" => responder_json(serde_json::json!({
            "linea": relay_request::lineas::destino(std::path::Path::new(texto("root")), texto("nombre"))
        })),
        "line.borrar_rama_remota" => responder_resultado(
            relay_request::lineas_remotas::borrar_rama_remota(texto("project"), texto("rama"))
                .map(|motivo| serde_json::json!({ "motivo": motivo })),
        ),
        "line.podar_remotas" => responder_resultado(relay_request::lineas_remotas::podar_remotas(
            std::path::Path::new(texto("root")),
            payload.get("linea").and_then(|v| v.as_str()),
        )),
        "line.en_linea" => responder_resultado(
            relay_request::lineas_sync::en_linea(
                payload.get("ln").unwrap_or(&serde_json::Value::Null),
            )
            .map(|head| serde_json::json!({ "head": head })),
        ),
        "line.sincronizar" => responder_resultado(relay_request::lineas_sync::sincronizar_linea(
            std::path::Path::new(texto("root")),
            texto("nombre"),
            payload
                .get("abortar")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        )),
        "line.integrar" => responder_resultado(relay_request::lineas_integra::integrar(
            std::path::Path::new(texto("root")),
            texto("nombre"),
            texto("id"),
            texto("ticket"),
            texto("tip"),
        )),
        "line.revertir_integra" => {
            responder_resultado(relay_request::lineas_integra::revertir_integra(
                std::path::Path::new(texto("root")),
                texto("nombre"),
                texto("id"),
                texto("ticket"),
                texto("motivo"),
            ))
        }
        otro => {
            eprintln!("relay request line: op desconocida {otro:?}");
            1
        }
    }
}

/// A line op's result: the value, or `{"error": ...}` the bridge raises as `ValueError`.
fn responder_resultado(resultado: Result<serde_json::Value, String>) -> i32 {
    responder_json(resultado.unwrap_or_else(|e| serde_json::json!({ "error": e })))
}

fn responder_json(valor: serde_json::Value) -> i32 {
    println!(
        "{}",
        serde_json::to_string(&valor).unwrap_or_else(|_| "{}".to_string())
    );
    0
}
/// `relay request show --id ID [--json] [--inbox DIR]`: prints the projection.
pub fn show(args: &[String]) -> i32 {
    let Some(raw_id) = take("--id", args) else {
        eprintln!("usage: relay request show --id ID [--json] [--inbox DIR]");
        return 2;
    };
    let id = match PedidoId::nuevo(raw_id) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("relay request show: invalid id ({e})");
            return 1;
        }
    };
    let ruta = relay_log::ruta_db(&inbox_root(args));
    let base = match relay_log::conectar(&ruta) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay request show: no database ({e})");
            return 1;
        }
    };
    match relay_log::leer(&base, &id) {
        Ok(Some(pedido)) => {
            if args.iter().any(|a| a == "--json") {
                match serde_json::to_string(&pedido) {
                    Ok(text) => println!("{text}"),
                    Err(e) => {
                        eprintln!("relay request show: cannot serialize ({e})");
                        return 1;
                    }
                }
            } else {
                println!("{} {}", pedido.id().as_str(), pedido.estado().nombre());
            }
            0
        }
        Ok(None) => {
            eprintln!("relay request show: unknown request {}", id.as_str());
            1
        }
        Err(e) => {
            eprintln!("relay request show: no database ({e})");
            1
        }
    }
}

/// One request whose sources disagree (C7): the receipt file, the `recibos`
/// row, the launch queue/log and the event projection, as observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desacuerdo {
    pub id: String,
    pub archivo: Option<String>,
    pub tabla: Option<String>,
    pub lanzamiento: Option<String>,
    pub evento: Option<String>,
}

fn mostrar(valor: &Option<String>) -> &str {
    valor.as_deref().unwrap_or("-")
}

/// True when two or more present sources name different states (old
/// spellings count as their canonical one; a missing source never votes).
#[must_use]
pub fn en_desacuerdo(d: &Desacuerdo) -> bool {
    let mut vistos = std::collections::BTreeSet::new();
    for fuente in [&d.archivo, &d.tabla, &d.lanzamiento, &d.evento] {
        if let Some(estado) = fuente.as_deref() {
            vistos.insert(relay_log::consultas::normalizar(estado));
        }
    }
    vistos.len() > 1
}

/// The event state as a receipt `status` (engine spellings, the ones the
/// readers derive from; new writers use the canonical alias when one exists).
fn estado_a_recibo(nombre: &str) -> Option<&'static str> {
    match nombre {
        "Alta" | "Encolado" | "Devuelto" => Some("encolado"),
        "Trabajando" => Some("lanzado"),
        "Entregado" => Some("delivered"),
        "EnRevision" | "EnColaMerge" => Some("en_gate"),
        "PrAbierta" => Some("registrado"),
        "Firmada" => Some("firmado"),
        "Mergeado" => Some("mergeado"),
        "Cerrado" => Some("closed"),
        "Detenido" => Some("bloqueado"),
        "Caido" => Some("sin_entrega"),
        "Descartado" => Some("discarded"),
        _ => None,
    }
}

fn estado_archivo(base: Option<&rusqlite::Connection>, inbox: &Path, id: &str) -> Option<String> {
    // Single source first: the `recibos` row. The live file stays as the
    // fallback for rows never projected (a retry without a projected file
    // writes no row yet).
    if let Some(estado) = base.and_then(|b| relay_log::consultas::estado_fila(b, id)) {
        return Some(estado);
    }
    let texto =
        std::fs::read_to_string(inbox.join(".lanzar").join(format!("{id}.delivery"))).ok()?;
    let datos: serde_json::Value = serde_json::from_str(&texto).ok()?;
    datos
        .get("status")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn estado_lanzamiento(
    base: Option<&rusqlite::Connection>,
    vivos: &std::collections::BTreeSet<String>,
    inbox: &Path,
    id: &str,
    en_log: bool,
) -> Option<String> {
    // The projected row wins over a stale queue file; otherwise the queue
    // files decide, and a live id (`vivos`) counts as launched like a log row.
    if let Some(estado) = base.and_then(|b| relay_log::consultas::estado_fila(b, id)) {
        return Some(estado);
    }
    let en_log = en_log || vivos.contains(id);
    let dir = inbox.join(".lanzar");
    for (sufijo, defecto) in [
        (".json.discarded", "discarded"),
        (".json.blocked", "bloqueado"),
        (".json.claim", "launching"),
        (".json", "encolado"),
    ] {
        let ruta = dir.join(format!("{id}{sufijo}"));
        if !ruta.is_file() {
            continue;
        }
        let estado = std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get("status").and_then(|s| s.as_str()).map(str::to_string));
        return Some(estado.unwrap_or_else(|| defecto.to_string()));
    }
    en_log.then(|| "lanzado".to_string())
}

/// Every request whose present sources disagree. Missing sources never vote:
/// without an event row an old request simply has nothing to project.
///
/// Single source (FUENTE-UNICA-R1): the id set starts from the table
/// (`vivos`, plus `por_linea` as the line-grouped check) and keeps the
/// legacy origins as a union — the launch files, the legacy `log` list and
/// both tables — so no id the files knew is lost. The `log` stays only a
/// membership list; liveness also counts `vivos`.
pub fn comparar(inbox: &Path) -> Result<Vec<Desacuerdo>, String> {
    let ruta = relay_log::ruta_db(inbox);
    let base = relay_log::conectar(&ruta).map_err(|e| format!("no database ({e})"))?;
    let vivos: std::collections::BTreeSet<String> = relay_log::vivos(&base)
        .map(|v| v.into_iter().collect())
        .unwrap_or_default();
    let lineas = relay_log::consultas::por_linea(&base).unwrap_or_default();
    let mut ids = std::collections::BTreeSet::new();
    ids.extend(vivos.iter().cloned());
    ids.extend(lineas.values().flatten().cloned());
    let lanzar = inbox.join(".lanzar");
    if let Ok(entradas) = std::fs::read_dir(&lanzar) {
        for entrada in entradas.flatten() {
            let nombre = entrada.file_name().to_string_lossy().to_string();
            for sufijo in [
                ".delivery",
                ".json.discarded",
                ".json.blocked",
                ".json.claim",
                ".json",
            ] {
                if let Some(id) = nombre.strip_suffix(sufijo) {
                    if !id.is_empty() && !id.starts_with('.') {
                        ids.insert(id.to_string());
                    }
                    break;
                }
            }
        }
    }
    let en_log: std::collections::BTreeSet<String> = std::fs::read_to_string(lanzar.join("log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v.get("id").and_then(|s| s.as_str()).map(str::to_string))
        .collect();
    ids.extend(en_log.iter().cloned());
    for tabla in [
        "SELECT id FROM recibos",
        "SELECT DISTINCT pedido FROM eventos",
    ] {
        if let Ok(mut consulta) = base.prepare(tabla) {
            if let Ok(filas) = consulta.query_map([], |fila| fila.get::<_, String>(0)) {
                ids.extend(filas.filter_map(|r| r.ok()));
            }
        }
    }
    let mut desacuerdos = Vec::new();
    for id in ids {
        let pid = match PedidoId::nuevo(&id) {
            Ok(pid) => pid,
            Err(_) => continue,
        };
        let evento = relay_log::leer(&base, &pid)
            .ok()
            .flatten()
            .and_then(|p| estado_a_recibo(p.estado().nombre()).map(str::to_string));
        let d = Desacuerdo {
            archivo: estado_archivo(Some(&base), inbox, &id),
            tabla: relay_log::consultas::estado_fila(&base, &id),
            lanzamiento: estado_lanzamiento(Some(&base), &vivos, inbox, &id, en_log.contains(&id)),
            evento,
            id,
        };
        if en_desacuerdo(&d) {
            desacuerdos.push(d);
        }
    }
    Ok(desacuerdos)
}

/// `relay request reconcile [--dry-run] [--inbox DIR]`: C7. The dry run
/// lists every request whose receipt, `recibos` row and launch log disagree
/// (the PO reviews it first); without it, each disagreement with an event
/// row projects the event state. Never reconciles without `--dry-run` by
/// accident: the flag is what separates listing from writing.
pub fn reconcile(args: &[String]) -> i32 {
    let seco = args.iter().any(|a| a == "--dry-run");
    let inbox = inbox_root(args);
    let desacuerdos = match comparar(&inbox) {
        Ok(desacuerdos) => desacuerdos,
        Err(e) => {
            eprintln!("relay request reconcile: {e}");
            return 1;
        }
    };
    if seco {
        for d in &desacuerdos {
            println!(
                "reconcile: {} archivo={} tabla={} lanzamiento={} evento={}",
                d.id,
                mostrar(&d.archivo),
                mostrar(&d.tabla),
                mostrar(&d.lanzamiento),
                mostrar(&d.evento),
            );
        }
        println!(
            "reconcile: {} desacuerdos (--dry-run, sin cambios)",
            desacuerdos.len()
        );
        return 0;
    }
    let sistema = Sistema;
    let mut base = match relay_log::conectar(&relay_log::ruta_db(&inbox)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay request reconcile: no database ({e})");
            return 1;
        }
    };
    let mut aplicados = 0;
    for d in &desacuerdos {
        let (Some(evento), Ok(pid)) = (d.evento.as_deref(), PedidoId::nuevo(&d.id)) else {
            println!("reconcile: {} sin evento; no se proyecta", d.id);
            continue;
        };
        let ruta = relay_request::recibo_escritor::ruta_recibo(&inbox, &pid);
        let mut datos = relay_log::mostrar_recibo(&base, &inbox, &pid)
            .ok()
            .flatten()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        datos.insert("id".into(), serde_json::Value::String(d.id.clone()));
        datos.insert(
            "status".into(),
            serde_json::Value::String(evento.to_string()),
        );
        datos.insert(
            "_sufijo".into(),
            serde_json::Value::String(".delivery".to_string()),
        );
        datos.insert(
            "_ruta".into(),
            serde_json::Value::String(ruta.display().to_string()),
        );
        let cuando = sistema.ahora();
        match relay_log::proyectar_recibo(
            &mut base,
            &inbox,
            &pid,
            &serde_json::Value::Object(datos),
            cuando.as_str(),
            "reconcile",
            "request-reconcile",
        ) {
            Ok(_) => {
                aplicados += 1;
                println!("reconcile: {} -> {evento}", d.id);
            }
            Err(e) => {
                eprintln!("relay request reconcile: {} no se proyecta ({e})", d.id);
                return 1;
            }
        }
    }
    println!(
        "reconcile: {aplicados} proyectados de {} desacuerdos",
        desacuerdos.len()
    );
    0
}

#[cfg(test)]
mod pruebas_reconcile {
    use super::*;

    fn d(
        archivo: Option<&str>,
        tabla: Option<&str>,
        lanzamiento: Option<&str>,
        evento: Option<&str>,
    ) -> Desacuerdo {
        Desacuerdo {
            id: "x".to_string(),
            archivo: archivo.map(str::to_string),
            tabla: tabla.map(str::to_string),
            lanzamiento: lanzamiento.map(str::to_string),
            evento: evento.map(str::to_string),
        }
    }

    #[test]
    fn el_desacuerdo_exige_dos_fuentes_distintas() {
        assert!(!en_desacuerdo(&d(None, None, None, None)));
        assert!(!en_desacuerdo(&d(Some("lanzado"), None, None, None)));
        assert!(en_desacuerdo(&d(
            Some("lanzado"),
            Some("descartado"),
            None,
            None
        )));
    }

    #[test]
    fn las_grafias_viejas_no_desacuerdan() {
        assert!(!en_desacuerdo(&d(
            Some("descartado"),
            Some("discarded"),
            Some("dropped"),
            None
        )));
        assert!(!en_desacuerdo(&d(
            Some("bloqueado"),
            Some("blocked"),
            None,
            None
        )));
        assert!(!en_desacuerdo(&d(
            Some("cerrado"),
            Some("closed"),
            None,
            None
        )));
    }

    #[test]
    fn el_evento_mapea_a_recibo_conocido() {
        assert_eq!(estado_a_recibo("Descartado"), Some("discarded"));
        assert_eq!(estado_a_recibo("Cerrado"), Some("closed"));
        assert_eq!(estado_a_recibo("Trabajando"), Some("lanzado"));
        assert_eq!(estado_a_recibo("Roto"), None);
    }
}
