//! Recording a launched session (RUST-91A-LANZADOR L3): ports
//! `launch._record_session`. One launch-log row per request (a second
//! session for the same request is refused), the dev's row in the sessions
//! registry, the claim removed, and the receipt taken to `lanzado`.

use super::reserva::escribir;
use super::tick::qdir;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{IntentoId, PedidoId, Sha, Ticket};
use rusqlite::TransactionBehavior;
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::Path;

/// `CAMPOS_REGISTRO`: the request fields the launch log keeps.
pub const CAMPOS: [&str; 21] = [
    "pm",
    "ticket",
    "prompt",
    "from",
    "id",
    "expected",
    "retry",
    "title",
    "project",
    "directory",
    "branch",
    "base",
    "gestion",
    "isolation",
    "linea",
    "harness",
    "perfil",
    "auto",
    "rama_pr",
    "pr_retry",
    "retry_sha",
];

fn campos(entry: &Value, sin_id: bool) -> Map<String, Value> {
    CAMPOS
        .iter()
        .filter(|k| !(sin_id && **k == "id"))
        .filter_map(|k| Some(((*k).to_string(), entry.get(*k)?.clone())))
        .collect()
}

/// `session_archive.registrar` for a dev: upsert by (session, role), no mailbox.
fn registrar_sesion(
    gestion: &Path,
    rol: &str,
    hash: &str,
    harness: &str,
    sesion: &str,
) -> Result<(), String> {
    let rol = rol.trim().to_lowercase();
    let ruta = gestion.join(".sesiones").join("registro.jsonl");
    let previas: Vec<Value> = std::fs::read_to_string(&ruta)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(Value::is_object)
        .collect();
    let fila =
        json!({"rol": rol, "hash": hash, "buzon": null, "harness": harness, "sesion": sesion});
    let mut texto = String::new();
    for f in previas.iter().filter(|f| {
        !(f.get("sesion").and_then(Value::as_str) == Some(sesion)
            && f.get("rol")
                .and_then(Value::as_str)
                .map(|r| r.trim().to_lowercase())
                .as_deref()
                == Some(rol.as_str()))
    }) {
        texto.push_str(&serde_json::to_string(f).map_err(|e| e.to_string())?);
        texto.push('\n');
    }
    texto.push_str(&serde_json::to_string(&fila).map_err(|e| e.to_string())?);
    texto.push('\n');
    relay_config::rutas::sesiones_de(gestion)?;
    let tmp = ruta.with_extension("jsonl.tmp");
    let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    f.write_all(texto.as_bytes())
        .and_then(|()| f.sync_all())
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &ruta).map_err(|e| e.to_string())
}

/// Records `sid` for the claimed `entry` (whose `_path` is its claim file).
pub fn registrar(
    root: &Path,
    entry: &Value,
    sid: &str,
    harness: &str,
    cuando: &str,
) -> Result<(), String> {
    let id = entry.get("id").and_then(Value::as_str).unwrap_or("");
    let previa = super::cuota::registros(root)
        .into_iter()
        .find(|e| e.get("id").and_then(Value::as_str) == Some(id));
    match previa
        .as_ref()
        .and_then(|p| p.get("session"))
        .and_then(Value::as_str)
    {
        Some(s) if s != sid => {
            return Err(format!(
                "pedido {id} asociado a dos sesiones; requiere revisión"
            ))
        }
        Some(_) => {}
        None => {
            if !root.is_dir() {
                return Err(format!("no existe el buzón {}", root.display()));
            }
            let mut fila = campos(entry, false);
            fila.insert("ts".into(), json!(cuando));
            fila.insert("session".into(), json!(sid));
            fila.insert("harness".into(), json!(harness));
            std::fs::create_dir_all(qdir(root)).map_err(|e| e.to_string())?;
            let mut log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(qdir(root).join("log"))
                .map_err(|e| e.to_string())?;
            writeln!(log, "{}", Value::Object(fila)).map_err(|e| e.to_string())?;
            let arbol = ["directory", "project"]
                .iter()
                .find_map(|k| entry.get(*k).and_then(Value::as_str));
            if let Some(hash) =
                relay_gate::arbol_config::hash_archivos(Path::new(arbol.unwrap_or("")))
            {
                let gestion = root.canonicalize().map_err(|e| e.to_string())?;
                let rol = entry.get("rol").and_then(Value::as_str).unwrap_or("dev");
                registrar_sesion(
                    gestion.parent().unwrap_or(&gestion),
                    rol,
                    &hash,
                    harness,
                    sid,
                )?;
            }
        }
    }
    if let Some(p) = entry.get("_path").and_then(Value::as_str) {
        let _ = std::fs::remove_file(p);
    }
    let recibo = qdir(root).join(format!("{id}.delivery"));
    let vigente: Value = crate::receipt_base::show(root, id)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let estado = relay_log::consultas::normalizar(
        vigente
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("lanzado"),
    );
    // The table holds one row per id: while the launcher owns the claim,
    // that row is the claim (`launching`), not the queued `.delivery`
    // (FUENTE-UNICA-R6 moved this read to the table; 2026-12-12 every launch
    // lost its session to this guard and identity checks refused the
    // deliveries).
    if !["encolado", "queued", "launching", "en_gate"].contains(&estado) {
        return Err(format!("transición {estado} → lanzado no permitida"));
    }
    let mut nuevo = vigente.as_object().cloned().unwrap_or_default();
    nuevo.entry("id").or_insert(json!(id));
    nuevo.insert("status".into(), json!("lanzado"));
    nuevo.extend(campos(entry, true));
    // The receipt carries the session too: deliver/register compare the
    // receipt against the launch record, and the log alone left it out
    // (2026-12-10: every native delivery failed identity).
    nuevo.insert("session".into(), json!(sid));
    emitir_lanzamiento(root, id, entry, sid, cuando)?;
    escribir(root, &recibo, &Value::Object(nuevo), cuando).map(|_| ())
}

/// CONS-MAQUINA R2: recording the launch emits its typed events here, where
/// branch/base/session are real facts (the queue entry was payload-only
/// until now). A missing projection is seeded at `Alta` and walks
/// `Lanzado` (branch/base from the prepared entry; attempt `I-1` assigned
/// here as the first attempt unless the entry carries one) and `Arrancado`
/// (the session just opened); a projection already `Encolado` only owes
/// `Arrancado`. The receipt write that follows then lands zero steps.
fn emitir_lanzamiento(
    root: &Path,
    id: &str,
    entry: &Value,
    sid: &str,
    cuando: &str,
) -> Result<(), String> {
    let pid = PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let vigente = relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())?;
    let actor = Actor::nuevo("lanzador").map_err(|e| e.to_string())?;
    let en = Instante::nuevo(cuando).map_err(|e| e.to_string())?;
    let campo = |clave: &str| {
        entry
            .get(clave)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let intento = || -> Result<IntentoId, String> {
        let crudo = campo("intento").unwrap_or("I-1");
        IntentoId::nuevo(crudo).map_err(|e| e.to_string())
    };
    fn registrar_tipado(
        base: &mut rusqlite::Connection,
        id: &str,
        evento: &Evento,
    ) -> Result<(), String> {
        let n = relay_log::consultas::next_event_id(base).unwrap_or(1);
        relay_log::registrar(base, evento, &format!("lanzador/{id}#{n}"), None)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    match vigente {
        None => {
            let ticket_txt =
                campo("ticket").ok_or_else(|| format!("{id}: sin ticket para lanzar"))?;
            let rama = campo("branch").ok_or_else(|| format!("{id}: sin branch para lanzar"))?;
            let base_sha_txt =
                campo("base").ok_or_else(|| format!("{id}: sin base para lanzar"))?;
            let ticket = Ticket::nuevo(ticket_txt).map_err(|e| e.to_string())?;
            let base_sha = Sha::nuevo(base_sha_txt).map_err(|e| e.to_string())?;
            let pedido = relay_core::estado::Pedido::nuevo(pid.clone(), ticket, rama.to_string());
            let tx = base
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            relay_log::sembrar(&tx, &pedido, cuando).map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            let intento = intento()?;
            let lanzado = registrar_tipado(
                &mut base,
                id,
                &Evento::Lanzado {
                    pedido: pid.clone(),
                    intento: intento.clone(),
                    base: base_sha,
                    rama: rama.to_string(),
                    actor: actor.clone(),
                    en: en.clone(),
                },
            );
            // `registrar` auto-imports legacy files on an empty base: the
            // import may already have seeded this order to `Encolado`
            // (its own `Lanzado`), in which case only `Arrancado` is owed.
            if let Err(e) = lanzado {
                let ya = relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())?;
                let encolado =
                    matches!(ya, Some(p) if *p.estado() == relay_core::estado::Estado::Encolado);
                if !encolado {
                    return Err(e);
                }
            }
            let sesion = relay_core::ids::SesionId::nuevo(sid).map_err(|e| e.to_string())?;
            registrar_tipado(
                &mut base,
                id,
                &Evento::Arrancado {
                    pedido: pid,
                    intento,
                    sesion,
                    actor,
                    en,
                },
            )
        }
        Some(p) if *p.estado() == relay_core::estado::Estado::Encolado => {
            let intento = p
                .intentos()
                .last()
                .map(|i| i.id().clone())
                .ok_or_else(|| format!("{id}: sin intento para arrancar"))?;
            let sesion = relay_core::ids::SesionId::nuevo(sid).map_err(|e| e.to_string())?;
            registrar_tipado(
                &mut base,
                id,
                &Evento::Arrancado {
                    pedido: pid,
                    intento,
                    sesion,
                    actor,
                    en,
                },
            )
        }
        Some(_) => Ok(()),
    }
}
