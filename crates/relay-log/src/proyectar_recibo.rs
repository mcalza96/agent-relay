//! Proyección de la vista de compatibilidad (RUST-22).
//!
//! `relay-log` es el único escritor de `inbox/.lanzar/<id>.json` y de sus
//! sufijos (`.claim/.blocked/.discarded/.delivery`). La proyección sale de la
//! tabla `pedidos`; el recibo se guarda también en `recibos` con su huella,
//! para que `verificar` distinga una escritura ajena.
//!
//! Ningún reloj ni entorno global: `ts`, `actor` y `origen` los pasa quien
//! llama desde el límite (`relay-cli`).

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use relay_core::estado::Estado;
use relay_core::ids::PedidoId;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{Map, Value};

use crate::importar_chain::proyectar;
use crate::{cohorte, proyeccion, Error, TIPO_LATIDO_CHECK};

/// Evento con el que el registro deja constancia de cada proyección escrita.
pub const TIPO_ESCRITURA: &str = "recibo.escrito";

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

/// Escritura atómica: tmp en el mismo directorio y `rename`.
fn escribir_atomico(ruta: &Path, contenido: &[u8]) -> Result<(), Error> {
    let padre = ruta.parent().ok_or_else(|| Error::Io {
        ruta: ruta.display().to_string(),
        motivo: "sin directorio padre".to_string(),
    })?;
    fs::create_dir_all(padre).map_err(|e| Error::Io {
        ruta: padre.display().to_string(),
        motivo: e.to_string(),
    })?;
    let temporal = PathBuf::from(format!("{}.tmp", ruta.display()));
    let mut archivo = fs::File::create(&temporal).map_err(|e| Error::Io {
        ruta: temporal.display().to_string(),
        motivo: e.to_string(),
    })?;
    archivo.write_all(contenido).map_err(|e| Error::Io {
        ruta: temporal.display().to_string(),
        motivo: e.to_string(),
    })?;
    archivo.sync_all().map_err(|e| Error::Io {
        ruta: temporal.display().to_string(),
        motivo: e.to_string(),
    })?;
    drop(archivo);
    fs::rename(&temporal, ruta).map_err(|e| Error::Io {
        ruta: ruta.display().to_string(),
        motivo: e.to_string(),
    })
}

/// Proyecta un pedido en su recibo legado y lo escribe como único escritor.
///
/// Devuelve el dict que los puentes Python reciben como proyección vigente.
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
            // Write back where readers look: a live `.delivery` wins, else
            // the suffix the row was projected with, else the state's.
            let fusion = Value::Object(fusion);
            let viva = ruta_recibo(raiz, id.as_str(), ".delivery");
            let ruta = if viva.is_file() {
                viva
            } else if SUFIJOS.contains(&sufijo_previo.as_str()) {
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

    escribir_atomico(&ruta, texto.as_bytes())?;
    Ok(Value::Object(recibo))
}

/// Reads one receipt through the table first, then the files.
///
/// The table wins when it has the row (the importer backfills live and
/// archived `.delivery` files, and the native writer updates both together):
/// a single source for every reader. Without a row, the live `.delivery`
/// file, then the archived one (queue stages and direct updates write files
/// without a projection, so the row can lag). Without a base (no event DB
/// yet) only the files answer: a reader never creates the DB.
/// Read-only: it never writes the base nor the files.
pub fn mostrar_recibo(
    base: &Connection,
    raiz: &Path,
    id: &PedidoId,
) -> Result<Option<Value>, Error> {
    if let Some(valor) = fila_recibo(base, id)? {
        return Ok(Some(valor));
    }
    Ok(leer_archivo(raiz, id))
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

/// [`mostrar_recibo`] for many ids in one pass (PANEL-RECIBOS-LOTE): the
/// table answers first for every id; files only fill the gaps (ids without
/// a row), so one call returns the same answer each id would get alone.
/// Unknown ids map to `None`. Without `base` (no event DB yet) only the
/// files answer: a reader never creates the DB.
pub fn mostrar_recibos(
    base: Option<&Connection>,
    raiz: &Path,
    ids: &[PedidoId],
) -> Result<BTreeMap<String, Option<Value>>, Error> {
    let mut consulta = match base {
        Some(b) => Some(b.prepare("SELECT datos FROM recibos WHERE id = ?1")?),
        None => None,
    };
    // The archive is walked at most once, and only when a row is missing.
    let mut archivados: Option<BTreeMap<String, Vec<PathBuf>>> = None;
    let mut out = BTreeMap::new();
    for id in ids {
        let mut valor = match consulta.as_mut() {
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
        if valor.is_none() {
            valor = archivo_de(raiz, id, &mut archivados);
        }
        out.insert(id.as_str().to_string(), valor);
    }
    Ok(out)
}

/// Live file first, then the archived one (the archive index is built at
/// most once per batch and shared across ids).
fn archivo_de(
    raiz: &Path,
    id: &PedidoId,
    archivados: &mut Option<BTreeMap<String, Vec<PathBuf>>>,
) -> Option<Value> {
    let nombre = format!("{}.delivery", id.as_str());
    if let Some(valor) = leer_json(&raiz.join(".lanzar").join(&nombre)) {
        return Some(valor);
    }
    if archivados.is_none() {
        *archivados = Some(indice_archivo(raiz));
    }
    let indice = archivados.as_ref()?;
    indice
        .get(&nombre)
        .and_then(|rutas| rutas.iter().find_map(|r| leer_json(r)))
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
    // Files without a row fill the gaps; rows always win.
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

/// Archived receipt files by name, each list in [`leer_archivo`]'s walk order.
fn indice_archivo(raiz: &Path) -> BTreeMap<String, Vec<PathBuf>> {
    let mut indice: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let mut pila = vec![raiz.join(".lanzar").join("archivo")];
    while let Some(dir) = pila.pop() {
        let Ok(entradas) = fs::read_dir(&dir) else {
            continue;
        };
        for entrada in entradas.flatten() {
            let ruta = entrada.path();
            if ruta.is_dir() {
                pila.push(ruta);
            } else if let Some(n) = ruta.file_name().and_then(|n| n.to_str()) {
                indice.entry(n.to_string()).or_default().push(ruta.clone());
            }
        }
    }
    indice
}

fn leer_json(ruta: &Path) -> Option<Value> {
    let texto = fs::read_to_string(ruta).ok()?;
    serde_json::from_str(&texto).ok()
}

/// El `.delivery` vivo y, si no, el archivado; `None` sin recibo legible.
fn leer_archivo(raiz: &Path, id: &PedidoId) -> Option<Value> {
    let nombre = format!("{}.delivery", id.as_str());
    let viva = raiz.join(".lanzar").join(&nombre);
    if let Some(valor) = leer_json(&viva) {
        return Some(valor);
    }
    let mut pila = vec![raiz.join(".lanzar").join("archivo")];
    while let Some(dir) = pila.pop() {
        let entradas = match fs::read_dir(&dir) {
            Ok(entradas) => entradas,
            Err(_) => continue,
        };
        for entrada in entradas.flatten() {
            let ruta = entrada.path();
            if ruta.is_dir() {
                pila.push(ruta);
            } else if ruta.file_name().is_some_and(|n| n == nombre.as_str()) {
                if let Some(valor) = leer_json(&ruta) {
                    return Some(valor);
                }
            }
        }
    }
    None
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
