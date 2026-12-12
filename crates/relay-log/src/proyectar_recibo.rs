//! Receipt projection into the event log (RUST-22; write cut FUENTE-UNICA-R4).
//!
//! `relay-log` is the single writer of the `recibos` table and of the
//! `recibo.escrito` event. Since the R4 write cut the projector no longer
//! writes the legacy compat files under `inbox/.lanzar/` (no new `.delivery`
//! or queue-stage files land there in normal operation); the stored row,
//! with its `huella`, is the projection. The importer still backfills legacy
//! files into the table, and `verificar` still compares any legacy file a
//! foreign writer may have left against the row fingerprint.
//!
//! No clock or global environment here: `ts`, `actor` and `origin` are
//! passed by the caller at the edge (`relay-cli`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use relay_core::estado::Estado;
use relay_core::ids::PedidoId;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{Map, Value};

use crate::importar_chain::proyectar;
use crate::{cohorte, proyeccion, Error, TIPO_LATIDO_CHECK};

/// Evento con el que el registro deja constancia de cada proyección escrita.
pub const TIPO_ESCRITURA: &str = "recibo.escrito";

/// File suffix of a delivered receipt (the live stage of the queue).
pub const DELIVERY_SUFFIX: &str = ".delivery";

/// Sufijos que hoy leen los módulos Python de la cola.
pub const SUFIJOS: [&str; 5] = [
    ".json",
    ".json.claim",
    ".json.blocked",
    ".json.discarded",
    ".delivery",
];

/// `status` que los lectores Python esperan para cada estado del pedido.
#[must_use]
pub fn estado_legacy(estado: &Estado) -> &'static str {
    match estado {
        Estado::Alta => "pending",
        Estado::Encolado => "encolado",
        Estado::Trabajando => "lanzado",
        Estado::Entregado => "delivered",
        Estado::EnRevision => "verified",
        Estado::PrAbierta { .. } => "registrado",
        Estado::Firmada { .. } => "firmado",
        Estado::EnColaMerge => "integrado",
        Estado::Mergeado => "mergeado",
        Estado::Cerrado => "closed",
        Estado::Detenido => "bloqueado",
        Estado::Caido => "sin_entrega",
        Estado::Devuelto => "superseded",
        Estado::Descartado => "descartado",
    }
}

/// El sufijo de hoy para cada estado: antes de entregar vive en la cola,
/// después en el recibo `.delivery`.
#[must_use]
pub fn sufijo(estado: &Estado) -> &'static str {
    match estado {
        Estado::Alta | Estado::Encolado => ".json",
        Estado::Trabajando => ".json.claim",
        Estado::Detenido => ".json.blocked",
        Estado::Descartado => ".json.discarded",
        _ => ".delivery",
    }
}

/// Huella estable del contenido exacto que se escribe (FNV-1a de 64 bits).
pub(crate) fn huella(bytes: &[u8]) -> String {
    let mut valor: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        valor ^= u64::from(*byte);
        valor = valor.wrapping_mul(0x100000001b3);
    }
    format!("{valor:016x}")
}

/// Traduce el `status` legado del puente al estado de la tabla pura.
fn destino(datos: &Value) -> Result<Estado, Error> {
    let estado = datos.get("status").and_then(Value::as_str).unwrap_or("");
    // `pending` es el estado con el que la cola nace en Python.
    let estado = if estado == "pending" {
        "encolado"
    } else {
        estado
    };
    let extension = datos.get("_sufijo").and_then(Value::as_str).unwrap_or("");
    Estado::desde_legacy(estado, extension).map_err(|e| Error::Importacion {
        origen: format!("proyección/{estado}"),
        motivo: e.to_string(),
    })
}

/// Ruta de la vista de compatibilidad.
fn ruta_recibo(raiz: &Path, id: &str, sufijo: &str) -> PathBuf {
    raiz.join(".lanzar").join(format!("{id}{sufijo}"))
}

/// Projects one request receipt into the event log and the `recibos` table.
///
/// Returns the receipt document as projected. No file is written
/// (FUENTE-UNICA-R4 write cut): the event insert and the `recibos` upsert
/// below are the whole projection.
pub fn proyectar_recibo(
    base: &mut Connection,
    raiz: &Path,
    id: &PedidoId,
    datos: &Value,
    ts: &str,
    actor: &str,
    origen: &str,
) -> Result<Value, Error> {
    // RECIBO-STUB-GATE: a payload without `_ruta` over an already projected
    // receipt merges over the stored row instead of replacing it whole. A
    // stub like `{"status":"lanzado","id":…}` used to wipe the launch
    // identity (branch/directory/base/project…) and, lacking `_ruta`, write
    // an orphan `.json.claim` nobody retired. Merging makes that loss
    // impossible by construction; callers that resolved their path (the
    // bridge and the native receipt writer always pass `_ruta`) keep the
    // exact-replacement semantics they already had.
    let previa = if datos.get("_ruta").is_none() {
        fila_cruda(base, id)?
    } else {
        None
    };
    let (efectivo, ruta_previa) = match (&previa, datos.as_object()) {
        (Some((texto_previo, sufijo_previo)), Some(campos)) => {
            let guardado: Value = serde_json::from_str(texto_previo).map_err(|e| Error::Json {
                motivo: e.to_string(),
            })?;
            let mut fusion = guardado.as_object().cloned().unwrap_or_default();
            for (clave, valor) in campos {
                fusion.insert(clave.clone(), valor.clone());
            }
            // Keep the suffix the row was projected with (the row is the
            // truth since the R4 write cut; no file is consulted), else the
            // state's suffix.
            let fusion = Value::Object(fusion);
            let ruta = if SUFIJOS.contains(&sufijo_previo.as_str()) {
                ruta_recibo(raiz, id.as_str(), sufijo_previo)
            } else {
                ruta_recibo(raiz, id.as_str(), sufijo(&destino(&fusion)?))
            };
            (fusion, Some(ruta))
        }
        _ => (datos.clone(), None),
    };
    let datos = &efectivo;
    let estado = destino(datos)?;
    // El puente pasa la ruta que Python ya había resuelto: la vista de
    // compatibilidad conserva el sufijo de siempre, aunque el estado interno
    // no coincida (p. ej. un `encolado` que nace directamente en `.delivery`).
    let ruta = ruta_previa.unwrap_or_else(|| {
        datos
            .get("_ruta")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| ruta_recibo(raiz, id.as_str(), sufijo(&estado)))
    });
    let extension = SUFIJOS
        .iter()
        .find(|s| ruta.to_string_lossy().ends_with(**s))
        .copied()
        .unwrap_or_else(|| sufijo(&estado));
    // Outside the typed cohort a chain the table cannot represent (manual
    // close without PR) does not block the legacy file; it only skips the view.

    let mut recibo: Map<String, Value> = datos.as_object().cloned().unwrap_or_default();
    recibo.retain(|clave, _| !clave.starts_with('_'));
    recibo.insert("id".to_string(), Value::String(id.as_str().to_string()));
    // La vista de compatibilidad conserva el `status` que el puente recibió:
    // los lectores Python distinguen `en_gate`/`delivered` y `excepcion` de
    // sus equivalentes tipados; la tabla solo decide el sufijo y el evento.
    // R4: el cierre desde `delivered` con PR (con `verified` y `cerrado-por`)
    // y el descarte con `motivo` llegan ya resueltos desde Python; el
    // proyector no los reinterpreta y conserva esas claves tal cual (paridad
    // `insta` en los tests del crate).
    let status = datos
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_else(|| estado_legacy(&estado));
    recibo.insert("status".to_string(), Value::String(status.to_string()));
    let texto = serde_json::to_string(&Value::Object(recibo.clone())).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let huella_actual = huella(texto.as_bytes());
    let datos_evento = serde_json::to_string(datos).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;

    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, ?3, ?4, ?5, ?6)",
        params![id.as_str(), TIPO_ESCRITURA, datos_evento, actor, ts, origen],
    )?;
    if cohorte::es_cohorte(&tx, id, datos)? {
        cohorte::avanzar(&tx, id, datos, &estado, origen)?;
    } else if let Ok((pedido, ts_pedido)) = proyectar(id, datos, &estado, origen) {
        proyeccion::guardar(&tx, &pedido, &ts_pedido)?;
    }
    tx.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET datos = excluded.datos, huella = excluded.huella,
         sufijo = excluded.sufijo, ts = excluded.ts",
        params![id.as_str(), texto, huella_actual, extension, ts],
    )?;
    tx.commit()?;

    // FUENTE-UNICA-R4 write cut: no compat file is written here any more.
    // `ruta` only carries the suffix the row keeps (derived above from the
    // caller's `_ruta` or the state's suffix); the committed row is the
    // projection readers answer from.
    let _ = &ruta;
    Ok(Value::Object(recibo))
}

/// Reads one receipt from the `recibos` table only (FUENTE-UNICA-R4).
///
/// The file fallback died with the write cut: the projector no longer
/// writes compat files, and the importer backfills every legacy file into
/// the table, so a missing row means a missing receipt, never a file to
/// consult. `raiz` is kept for call-site compatibility and is not read.
/// Read-only: it never writes the base nor any file.
pub fn mostrar_recibo(
    base: &Connection,
    _raiz: &Path,
    id: &PedidoId,
) -> Result<Option<Value>, Error> {
    fila_recibo(base, id)
}

/// Raw stored `(datos, sufijo)` of `id`, if the table already has its row.
fn fila_cruda(base: &Connection, id: &PedidoId) -> Result<Option<(String, String)>, Error> {
    base.query_row(
        "SELECT datos, sufijo FROM recibos WHERE id = ?1",
        [id.as_str()],
        |fila| Ok((fila.get::<_, String>(0)?, fila.get::<_, String>(1)?)),
    )
    .optional()
    .map_err(Error::from)
}

/// The table document of `id`, if any.
fn fila_recibo(base: &Connection, id: &PedidoId) -> Result<Option<Value>, Error> {
    let fila: Option<String> = base
        .query_row(
            "SELECT datos FROM recibos WHERE id = ?1",
            [id.as_str()],
            |fila| fila.get(0),
        )
        .optional()?;
    fila.map(|texto| serde_json::from_str(&texto))
        .transpose()
        .map_err(|e| Error::Json {
            motivo: e.to_string(),
        })
}

/// Many receipts in one pass (PANEL-RECIBOS-LOTE): the table row for
/// every id, exactly what the per-id [`mostrar_recibo`] answers (one
/// semantic since FUENTE-UNICA-S2 item 4b: the `recibos` table, with the
/// importer run once backfilling any legacy file). Unknown ids map to
/// `None`. Without `base` (no event DB yet) every id maps to `None`: a
/// reader never creates the DB and the files no longer answer here — the
/// fleet enumerations ([`mostrar_todos`], [`recibos_con_ruta`]) keep
/// their legacy gap-fill for not-yet-imported files.
pub fn mostrar_recibos(
    base: Option<&Connection>,
    _raiz: &Path,
    ids: &[PedidoId],
) -> Result<BTreeMap<String, Option<Value>>, Error> {
    let mut consulta = match base {
        Some(b) => Some(b.prepare("SELECT datos FROM recibos WHERE id = ?1")?),
        None => None,
    };
    let mut out = BTreeMap::new();
    for id in ids {
        let valor = match consulta.as_mut() {
            Some(consulta) => {
                let fila: Option<String> = consulta
                    .query_row([id.as_str()], |fila| fila.get(0))
                    .optional()?;
                fila.map(|texto| serde_json::from_str(&texto))
                    .transpose()
                    .map_err(|e| Error::Json {
                        motivo: e.to_string(),
                    })?
            }
            None => None,
        };
        out.insert(id.as_str().to_string(), valor);
    }
    Ok(out)
}

/// Grafts the ticket of the id prefix when the document carries none
/// (`relay-request` applied this over its wrapper: every reader matches
/// by `ticket`, and many receipts carry none).
fn graft_ticket(id: &str, datos: &mut Value) {
    if datos.get("ticket").and_then(Value::as_str).is_some() {
        return;
    }
    let prefijo = id.split("--").next().unwrap_or("");
    let mut bytes = prefijo.bytes();
    let valido = matches!(bytes.next(), Some(b) if b.is_ascii_alphanumeric())
        && prefijo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-');
    if valido {
        if let Some(mapa) = datos.as_object_mut() {
            mapa.insert("ticket".to_string(), Value::String(prefijo.to_string()));
        }
    }
}

/// The receipt of `id` under the inbox root `root`: the `recibos` table
/// row first, the live `.delivery` file only for gap ids (no row yet —
/// a legacy file the importer has not backfilled, or a fresh inbox
/// without a base). This is the root-based reader that absorbed the old
/// `recibo_escritor::leer_recibo` wrapper, gap-fill included, so its
/// callers keep their exact answer; the strict pair [`mostrar_recibo`]/
/// [`mostrar_recibos`] is table-only since FUENTE-UNICA-S2 item 4b and
/// agrees for every id. Read-only: never creates the base.
#[must_use]
pub fn receipt_at(root: &Path, id: &str) -> Option<Value> {
    let pid = PedidoId::nuevo(id).ok()?;
    if let Some(base) = crate::connect_if_present(&crate::ruta_db(root)) {
        if let Ok(Some(valor)) = mostrar_recibo(&base, root, &pid) {
            return Some(valor);
        }
    }
    leer_json(&ruta_recibo(root, pid.as_str(), DELIVERY_SUFFIX)).filter(Value::is_object)
}

/// The canonical live path of the receipt of `id` under `root`
/// (`<root>/.lanzar/<id>` + [`DELIVERY_SUFFIX`]), whether or not the
/// file exists.
#[must_use]
pub fn live_receipt_path(root: &Path, id: &str) -> PathBuf {
    ruta_recibo(root, id, DELIVERY_SUFFIX)
}

/// Every receipt with its path, sorted by path, documents verbatim (no
/// ticket graft): the enumeration the preview/reconcile readers consume
/// exactly as stored. Root-based twin of [`receipts_with_path_at`].
pub fn receipts_with_paths(
    base: Option<&Connection>,
    raiz: &Path,
) -> Result<Vec<(String, PathBuf, Value)>, Error> {
    recibos_con_ruta(base, raiz)
}

/// Every receipt with its path under the inbox root `root`, sorted by
/// path, ticket graft included: the root-based form of
/// [`recibos_con_ruta`] for callers that hold only the root (the answer
/// the deleted `relay-request` wrapper gave).
#[must_use]
pub fn receipts_with_path_at(root: &Path) -> Vec<(String, PathBuf, Value)> {
    let base = crate::connect_if_present(&crate::ruta_db(root));
    recibos_con_ruta(base.as_ref(), root)
        .unwrap_or_default()
        .into_iter()
        .map(|(id, ruta, mut datos)| {
            graft_ticket(&id, &mut datos);
            (id, ruta, datos)
        })
        .collect()
}

/// The launch queue of the inbox root `root`: the root-based form of
/// [`show_queue`] for callers that hold only the root.
#[must_use]
pub fn queue_at(root: &Path) -> Vec<QueueEntry> {
    let base = crate::connect_if_present(&crate::ruta_db(root));
    show_queue(base.as_ref(), root)
}

/// The queue entry of `id` under `root`, if the queue (table rows plus
/// live files, inside `relay-log`) holds it at any stage.
#[must_use]
pub fn queue_entry_at(root: &Path, id: &str) -> Option<QueueEntry> {
    queue_at(root)
        .into_iter()
        .find(|e| e.name.strip_suffix(&e.suffix).unwrap_or(&e.name) == id)
}

/// Ids with a terminal certificate under the inbox root `root`: a FINAL
/// `.delivery` (live or archived) or a discarded queue record (live or
/// archived). The walk lives here (FUENTE-UNICA-S2 item 4c) so the
/// launch-log archiver never scans the queue directory itself.
#[must_use]
pub fn terminal_ids_at(root: &Path) -> std::collections::HashSet<String> {
    let qdir = root.join(".lanzar");
    let mut finales = std::collections::HashSet::new();
    for base in [qdir.clone(), qdir.join("archivo")] {
        let Ok(rd) = fs::read_dir(&base) else {
            continue;
        };
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_dir() {
                if let Ok(rd2) = fs::read_dir(&p) {
                    for f in rd2.filter_map(|f| f.ok()) {
                        nota_final(f.path(), &mut finales);
                    }
                }
                continue;
            }
            nota_final(p, &mut finales);
        }
    }
    finales
}

fn nota_final(p: PathBuf, finales: &mut std::collections::HashSet<String>) {
    let nombre = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(pid) = nombre.strip_suffix(".json.discarded") {
        finales.insert(pid.to_string());
    } else if nombre.ends_with(DELIVERY_SUFFIX) {
        if let Some(m) = leer_json(&p).and_then(|v| v.as_object().cloned()) {
            let estado = m.get("status").and_then(Value::as_str).unwrap_or("");
            let pid = m
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| nombre.trim_end_matches(DELIVERY_SUFFIX).to_string());
            if crate::consultas::es_final(estado) {
                finales.insert(pid);
            }
        }
    }
}

/// The discarded queue records of the inbox root `root`, as
/// `(request id, queue note)` sorted by file name. The legacy migration
/// (`dev_worktree migrar-descartes`) reads these files by definition;
/// the enumeration lives here so no caller walks `.lanzar` itself
/// (FUENTE-UNICA-S2 item 4c).
#[must_use]
pub fn discarded_queue_at(root: &Path) -> Vec<(String, String)> {
    let qdir = root.join(".lanzar");
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(&qdir) {
        let mut nombres: Vec<String> = rd
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".json.discarded"))
            .collect();
        nombres.sort();
        for nombre in nombres {
            let id = nombre.trim_end_matches(".json.discarded").to_string();
            let motivo = leer_json(&qdir.join(&nombre))
                .and_then(|d| d.get("motivo").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_default();
            out.push((id, motivo));
        }
    }
    out
}

/// Every receipt document by id: the single enumeration behind the readers
/// (FUENTE-UNICA-R1). With a base, the id set is the table plus the walked
/// files (so a receipt written after the last import still answers, exactly
/// like the old file walk) and each document is the table row first, then
/// the live file, then the archived one; without a base, the live
/// `.delivery` files plus the archived ones, last write wins, exactly like
/// the old reader-side walk (archived files sort after live ones, so an id
/// present in both answers the archived document). No traversal ever leaves
/// relay-log: readers call this instead of walking `.lanzar`.
pub fn mostrar_todos(
    base: Option<&Connection>,
    raiz: &Path,
) -> Result<BTreeMap<String, Value>, Error> {
    let archivos = rutas_recibos(raiz);
    let mut por_archivo: BTreeMap<String, Value> = BTreeMap::new();
    for ruta in &archivos {
        if let Some(datos) = leer_json(ruta) {
            por_archivo.insert(id_de(ruta, &datos), datos);
        }
    }
    let Some(base) = base else {
        return Ok(por_archivo);
    };
    let mut consulta = base.prepare("SELECT id, datos FROM recibos ORDER BY id")?;
    let filas = consulta.query_map([], |fila| {
        let id: String = fila.get(0)?;
        let texto: String = fila.get(1)?;
        Ok((id, texto))
    })?;
    let mut out = BTreeMap::new();
    for fila in filas {
        let (id, texto) = fila?;
        let datos: Value = serde_json::from_str(&texto).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?;
        out.insert(id, datos);
    }
    // Receipts without a row fill the gaps; rows always win.
    for (id, datos) in por_archivo {
        out.entry(id).or_insert(datos);
    }
    Ok(out)
}

/// `(id, path, data)` over the same enumeration as [`mostrar_todos`]: the
/// single path-aware reader (FUENTE-UNICA-R1). The path is the live file
/// when it exists, else the archived one, else the canonical live path.
/// Sorted by path, like the old walk.
pub fn recibos_con_ruta(
    base: Option<&Connection>,
    raiz: &Path,
) -> Result<Vec<(String, PathBuf, Value)>, Error> {
    let archivos = rutas_recibos(raiz);
    let mut por_archivo: BTreeMap<String, (PathBuf, Value)> = BTreeMap::new();
    for ruta in &archivos {
        if let Some(datos) = leer_json(ruta) {
            por_archivo.insert(id_de(ruta, &datos), (ruta.clone(), datos));
        }
    }
    let mut filas: BTreeMap<String, Value> = BTreeMap::new();
    if let Some(base) = base {
        let mut consulta = base.prepare("SELECT id, datos FROM recibos ORDER BY id")?;
        let leidas = consulta.query_map([], |fila| {
            let id: String = fila.get(0)?;
            let texto: String = fila.get(1)?;
            Ok((id, texto))
        })?;
        for fila in leidas {
            let (id, texto) = fila?;
            let datos: Value = serde_json::from_str(&texto).map_err(|e| Error::Json {
                motivo: e.to_string(),
            })?;
            filas.insert(id, datos);
        }
    }
    let mut out = Vec::new();
    for (id, datos) in &filas {
        let ruta = por_archivo
            .get(id)
            .map(|(ruta, _)| ruta.clone())
            .unwrap_or_else(|| raiz.join(".lanzar").join(format!("{id}.delivery")));
        out.push((id.clone(), ruta, datos.clone()));
    }
    for (id, (ruta, datos)) in &por_archivo {
        if !filas.contains_key(id) {
            out.push((id.clone(), ruta.clone(), datos.clone()));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(out)
}

/// Queue suffixes the launch queue readers enumerate (FUENTE-UNICA-R3),
/// longest first so suffix stripping reads the stage, not a prefix of it.
const QUEUE_SUFFIXES: [&str; 4] = [".json.discarded", ".json.blocked", ".json.claim", ".json"];

/// One launch-queue entry as [`show_queue`] answers it (FUENTE-UNICA-R3):
/// the name and path the old file walk produced, plus the table `ts` of a
/// base-backed row (or the file mtime, in the native ISO shape, for a file
/// that only exists on disk).
#[derive(Debug, Clone, PartialEq)]
pub struct QueueEntry {
    /// File name (`<id><suffix>`), the sort key of the old walk.
    pub name: String,
    /// Queue suffix of the entry (`.json`, `.json.claim`, `.json.blocked`,
    /// `.json.discarded`): the live stage, read here so no engine reader
    /// re-derives it from the file name (FUENTE-UNICA-R5).
    pub suffix: String,
    /// Live file path when the file exists, else the canonical queue path.
    pub path: PathBuf,
    /// Queue document (table row first when the row tracks the same file).
    pub data: Value,
    /// Row `ts`, or the file mtime as `YYYY-MM-DDTHH:MM:SSZ`.
    pub ts: String,
}

/// File mtime of `ruta` in the native ISO shape (the importer owns the
/// civil-date algorithm; epoch `0` reads as the epoch stamp).
fn mtime_iso(ruta: &Path) -> String {
    let secs = fs::metadata(ruta)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    crate::importar::iso_mtime(secs)
}

/// Every launch-queue entry (`*.json` and its stage suffixes, top level of
/// `.lanzar`): the single queue enumeration (FUENTE-UNICA-R3), moved here so
/// no engine reader walks the queue directory itself.
///
/// The set is the union of the table queue rows and the live queue files,
/// keyed by request id: an id with a live file keeps the file's name and
/// path (the file's suffix is the current stage; a rename after projection
/// lags the row suffix by construction), and takes the row document only
/// when the row tracks that exact file. An id with only a row (file gone)
/// answers the row. Without a base the files alone answer, exactly like the
/// old walk. Sorted by name.
pub fn show_queue(base: Option<&Connection>, raiz: &Path) -> Vec<QueueEntry> {
    let mut rows: BTreeMap<String, crate::consultas::QueueRow> = BTreeMap::new();
    if let Some(base) = base {
        for row in crate::consultas::queue_rows(base).unwrap_or_default() {
            rows.insert(row.id.clone(), row);
        }
    }
    let mut entries = Vec::new();
    let mut file_ids = std::collections::BTreeSet::new();
    if let Ok(rd) = fs::read_dir(raiz.join(".lanzar")) {
        let mut rutas: Vec<PathBuf> = rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| QUEUE_SUFFIXES.iter().any(|s| n.ends_with(s)))
            })
            .collect();
        rutas.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        for ruta in rutas {
            let nombre = ruta
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Some(sufijo) = QUEUE_SUFFIXES.iter().find(|s| nombre.ends_with(**s)) else {
                continue;
            };
            let Some(datos) = leer_json(&ruta).filter(Value::is_object) else {
                continue;
            };
            let id = nombre.strip_suffix(sufijo).unwrap_or(&nombre).to_string();
            file_ids.insert(id.clone());
            let datos = match rows.get(&id) {
                Some(row) if row.suffix == *sufijo => row.data.clone(),
                _ => datos,
            };
            entries.push(QueueEntry {
                name: nombre,
                suffix: (*sufijo).to_string(),
                path: ruta.clone(),
                data: datos,
                ts: mtime_iso(&ruta),
            });
        }
    }
    for (id, row) in &rows {
        if file_ids.contains(id) {
            continue;
        }
        let nombre = format!("{}{}", row.id, row.suffix);
        entries.push(QueueEntry {
            path: raiz.join(".lanzar").join(&nombre),
            name: nombre,
            suffix: row.suffix.clone(),
            data: row.data.clone(),
            ts: row.ts.clone(),
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries
}

/// Every `.delivery` document by id (FUENTE-UNICA-R3): the table
/// `.delivery` rows plus the legacy files that fill the gaps (live first,
/// then archived), deduplicated by id with the row winning. Without a base
/// the files alone answer. Sorted by id. This is the enumeration behind
/// `resuelto_io::recibos_de` and the finished-dev pass; no reader walks
/// `.lanzar/archivo` itself any more. (Per-id [`mostrar_recibo`] reads the
/// table only since FUENTE-UNICA-R4; this enumeration keeps its gap-fill
/// for legacy files the importer has not backfilled yet.)
pub fn show_deliveries(base: Option<&Connection>, raiz: &Path) -> Vec<(String, Value)> {
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    for ruta in rutas_recibos(raiz) {
        if let Some(datos) = leer_json(&ruta).filter(Value::is_object) {
            out.entry(id_de(&ruta, &datos)).or_insert(datos);
        }
    }
    if let Some(base) = base {
        for (id, datos) in crate::consultas::delivery_rows(base).unwrap_or_default() {
            out.insert(id, datos);
        }
    }
    out.into_iter().collect()
}

/// Whether a live queue stage still sustains `id` (FUENTE-UNICA-R3): the
/// table row sits at `.json`, `.json.claim` or `.json.blocked`, or such a
/// file exists in `.lanzar` (existence, not parseability, decides — an
/// unreadable queue file still names a wait the stuck sweeper must not
/// invent away). A discarded stage sustains nothing. The two sources are
/// OR-ed so a stale row suffix never hides a live file and vice versa.
pub fn queue_sustains(base: Option<&Connection>, raiz: &Path, id: &str) -> bool {
    if let Some(base) = base {
        if crate::consultas::row_suffix(base, id)
            .is_some_and(|suf| [".json", ".json.claim", ".json.blocked"].contains(&suf.as_str()))
        {
            return true;
        }
    }
    [".json", ".json.claim", ".json.blocked"]
        .iter()
        .any(|suf| raiz.join(".lanzar").join(format!("{id}{suf}")).exists())
}

/// Live files' project names from the launch queue (`<inbox>/.lanzar/*.json`,
/// top level only): the single queue-side walk behind `recursos projects`
/// (FUENTE-UNICA-R1 moved it here from the reader). Sorted and deduplicated.
/// Queue entries are not receipts, so the receipt importer does not cover
/// them; without an event base this is how the file answer is built.
pub fn proyectos_cola(raiz: &Path) -> Vec<String> {
    let mut proyectos = Vec::new();
    let Ok(rd) = fs::read_dir(raiz.join(".lanzar")) else {
        return proyectos;
    };
    let mut rutas: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".json"))
        .collect();
    rutas.sort();
    for ruta in rutas {
        let proyecto = fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("project").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        if !proyecto.is_empty() && !proyectos.contains(&proyecto) {
            proyectos.push(proyecto);
        }
    }
    proyectos
}

/// Live `*.delivery` plus `archivo/**`, sorted and deduplicated: the only
/// file walk left (FUENTE-UNICA-R1 moved it here from the readers).
fn rutas_recibos(raiz: &Path) -> Vec<PathBuf> {
    let dir = raiz.join(".lanzar");
    let mut rutas = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.filter_map(|e| e.ok()) {
            if e.file_name().to_string_lossy().ends_with(".delivery") {
                rutas.push(e.path());
            }
        }
    }
    let mut pila = vec![dir.join("archivo")];
    while let Some(d) = pila.pop() {
        if let Ok(rd) = fs::read_dir(&d) {
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path();
                if p.is_dir() {
                    pila.push(p);
                } else if p.extension().is_some_and(|x| x == "delivery") {
                    rutas.push(p);
                }
            }
        }
    }
    rutas.sort();
    rutas.dedup();
    rutas
}

/// Receipt id: `datos.id`, else the file stem (like the old readers).
fn id_de(ruta: &Path, datos: &Value) -> String {
    datos.get("id").and_then(|v| v.as_str()).map_or_else(
        || {
            ruta.file_stem()
                .map_or(String::new(), |n| n.to_string_lossy().into_owned())
        },
        str::to_string,
    )
}

fn leer_json(ruta: &Path) -> Option<Value> {
    let texto = fs::read_to_string(ruta).ok()?;
    serde_json::from_str(&texto).ok()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Informe {
    pub revisados: usize,
    pub ajenas: Vec<String>,
    pub sin_proyeccion: Vec<String>,
    pub eventos_desde_tick: usize,
}

impl Informe {
    /// Texto para la CLI: una línea por escritura ajena.
    #[must_use]
    pub fn a_texto(&self) -> String {
        let mut texto = format!(
            "verificar: {} recibos esperados, {} escrituras ajenas, {} sin proyección, \
             {} eventos desde el último check.tick\n",
            self.revisados,
            self.ajenas.len(),
            self.sin_proyeccion.len(),
            self.eventos_desde_tick
        );
        for ruta in &self.ajenas {
            texto.push_str(&format!("escritura ajena: {ruta}\n"));
        }
        for ruta in &self.sin_proyeccion {
            texto.push_str(&format!("sin proyección: {ruta}\n"));
        }
        texto
    }
}

/// Cuenta los eventos a partir del último `check.tick`: el check consume su
/// propio evento en vez de depender de las vueltas del fondo (M-26/M-95).
fn eventos_desde_tick(base: &Connection) -> Result<usize, Error> {
    let ultimo: Option<i64> = base
        .query_row(
            "SELECT id FROM eventos WHERE tipo = ?1 ORDER BY id DESC LIMIT 1",
            [TIPO_LATIDO_CHECK],
            |fila| fila.get(0),
        )
        .optional()?;
    let total: i64 = match ultimo {
        Some(desde) => base.query_row(
            "SELECT COUNT(*) FROM eventos WHERE id >= ?1",
            [desde],
            |fila| fila.get(0),
        )?,
        None => 0,
    };
    Ok(usize::try_from(total).unwrap_or(0))
}

/// Compara los archivos de la cola con la huella que dejó la proyección.
pub fn verificar(base: &Connection, raiz: &Path) -> Result<Informe, Error> {
    let mut consulta = base.prepare("SELECT id, huella, sufijo FROM recibos")?;
    let filas = consulta.query_map([], |fila| {
        Ok((
            fila.get::<_, String>(0)?,
            fila.get::<_, String>(1)?,
            fila.get::<_, String>(2)?,
        ))
    })?;
    let mut esperados: BTreeMap<String, (String, String)> = BTreeMap::new();
    for fila in filas {
        let (id, huella, sufijo) = fila?;
        esperados.insert(id, (huella, sufijo));
    }

    let mut informe = Informe {
        eventos_desde_tick: eventos_desde_tick(base)?,
        ..Informe::default()
    };
    for (id, (huella_esperada, sufijo)) in &esperados {
        let ruta = ruta_recibo(raiz, id, sufijo);
        if let Ok(contenido) = fs::read(&ruta) {
            informe.revisados += 1;
            if huella(&contenido) != *huella_esperada {
                informe.ajenas.push(ruta.display().to_string());
            }
        }
    }

    let lanzar = raiz.join(".lanzar");
    let entradas = match fs::read_dir(&lanzar) {
        Ok(entradas) => entradas,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(informe),
        Err(e) => {
            return Err(Error::Io {
                ruta: lanzar.display().to_string(),
                motivo: e.to_string(),
            })
        }
    };
    for entrada in entradas {
        let entrada = match entrada {
            Ok(entrada) => entrada,
            Err(_) => continue,
        };
        let nombre = entrada.file_name().to_string_lossy().to_string();
        let extension = SUFIJOS.iter().find(|sufijo| nombre.ends_with(**sufijo));
        let Some(extension) = extension else {
            continue;
        };
        let id = nombre.strip_suffix(*extension).unwrap_or(nombre.as_str());
        if esperados.contains_key(id) {
            continue;
        }
        informe
            .sin_proyeccion
            .push(entrada.path().display().to_string());
    }
    Ok(informe)
}
