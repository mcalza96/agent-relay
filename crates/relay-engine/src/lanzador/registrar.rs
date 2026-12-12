//! Recording a launched session (RUST-91A-LANZADOR L3): ports
//! `launch._record_session`. One launch-log row per request (a second
//! session for the same request is refused), the dev's row in the sessions
//! registry, the claim removed, and the receipt taken to `lanzado`.

use super::reserva::escribir;
use super::tick::qdir;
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

/// The identity of one launch, built once: the exact fields the launch log
/// row and the receipt share. Automatic and manual launches both record
/// through here, so neither path can leave the receipt with a different (or
/// missing) identity than the log — `session` included, which only the
/// launcher knows at record time and no queue payload carries.
fn identidad(entry: &Value, sid: &str, harness: &str) -> Map<String, Value> {
    let mut fila = campos(entry, false);
    fila.insert("session".into(), json!(sid));
    fila.insert("harness".into(), json!(harness));
    fila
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
            let mut fila = identidad(entry, sid, harness);
            fila.insert("ts".into(), json!(cuando));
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
    // `launching` is this launch's own claim phase: the table-first receipt
    // read sees the claim payload the launch itself projected (fase/cli),
    // not the `encolado` the `.delivery` file still carries, and rejecting
    // it left the receipt without the session the log row has (every
    // launch after the table-first read landed, automatic or manual).
    // `lanzado` re-recorded with the same session (the guard above) is
    // idempotent.
    if !["encolado", "en_gate", "launching", "lanzado"].contains(&estado) {
        return Err(format!("transición {estado} → lanzado no permitida"));
    }
    // One identity for log and receipt: the receipt starts from whatever
    // the row accumulated, then the launch identity built above overwrites
    // every shared field, `session` included (deliver/discard/close
    // compare the receipt against the launch record).
    let mut nuevo = vigente.as_object().cloned().unwrap_or_default();
    nuevo.entry("id").or_insert(json!(id));
    nuevo.insert("status".into(), json!("lanzado"));
    nuevo.extend(identidad(entry, sid, harness));
    escribir(root, &recibo, &Value::Object(nuevo), cuando).map(|_| ())
}
