//! The receipt writer front (RUST-66 paso 2, A2): port of
//! `messaging.store.proyectar_recibo`. Under the launch-queue lock it reads
//! the live receipt, checks the compare-and-swap photo and the allowed
//! transition, merges the change and hands the result to the single
//! projection writer (`relay_log::registrar_recibo`).

use relay_core::entorno::{Reloj, Sistema};
use relay_core::ids::PedidoId;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

use crate::lineas_descarte::Guardia;

/// Receipts in these states are final: nothing updates them.
const TERMINALES: &[&str] = &["closed", "discarded"];

/// Suffixes the projection keeps on the legacy path.
const SUFIJOS: &[&str] = &[
    ".json.discarded",
    ".json.blocked",
    ".claim",
    ".json",
    ".delivery",
];

/// One change to a receipt; the fields mirror the projector's kwargs.
#[derive(Debug, Default, Clone)]
pub struct Cambio {
    /// Target state; `None` keeps the current one.
    pub a: Option<String>,
    /// Fields merged into the receipt (never `status`).
    pub datos: Map<String, Value>,
    /// Fields removed before the merge.
    pub quitar: Vec<String>,
    /// CAS photo: the receipt must equal it.
    pub esperado: Option<Value>,
    /// Worktree commit, required to move `sin_entrega` back to `en_gate`.
    pub commit: Option<String>,
    /// Receipt path when the caller resolved it (queue-stage receipts).
    pub ruta: Option<PathBuf>,
    /// Message when the CAS photo does not match.
    pub mensaje_cambio: Option<String>,
}

/// Path of the live receipt: `<root>/.lanzar/<id>.delivery`.
pub fn ruta_recibo(root: &Path, id: &PedidoId) -> PathBuf {
    root.join(".lanzar")
        .join(format!("{}.delivery", id.as_str()))
}

/// The live receipt of `id`: the `recibos` table first (through the single
/// fallback `mostrar_recibo`, which fills gaps from the files), the live
/// `.delivery` file only without an event base. Read-only: it never writes
/// the base nor the files, and it never creates a missing event base. `None`
/// without a legible receipt in either place.
pub fn leer_recibo(root: &Path, id: &str) -> Option<Value> {
    let pid = PedidoId::nuevo(id).ok()?;
    let db = relay_log::ruta_db(root);
    if db.is_file() {
        if let Ok(base) = relay_log::conectar(&db) {
            if let Ok(valor) = relay_log::mostrar_recibo(&base, root, &pid) {
                if valor.is_some() {
                    return valor;
                }
            }
        }
    }
    std::fs::read_to_string(ruta_recibo(root, &pid))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(Value::is_object)
}

fn movibles(a: &str) -> Option<&'static [&'static str]> {
    match a {
        "sin_entrega" => Some(&["encolado", "bloqueado", "lanzado", "en_gate"]),
        "lanzado" => Some(&["encolado", "en_gate"]),
        _ => None,
    }
}

/// Working states a delivered receipt never moves back to (B2): `delivered`
/// does not regress. Only states the `movibles` table does not police
/// (`sin_entrega` and `lanzado` keep their classic message there); forward
/// states (`superseded`, `registrado`, ...) stay open, and an idempotent
/// rewrite to `delivered` itself stays open too.
const SIN_REGRESO: &[&str] = &["encolado", "bloqueado", "en_gate", "pending"];

/// Refuse a receipt move the old `store.proyectar_recibo` refused, plus the
/// native bug (B2): a terminal receipt never reopens, `delivered` never
/// regresses to a working state, and a missing receipt never moves toward
/// `sin_entrega` or `lanzado` (a foreign id creates no ghost claim).
///
/// Pure over the live `status` and the target state, so both the typed
/// change (`aplicar`) and the legacy merged door share the one rule. The
/// terminal message echoes the stored spelling, as the old writer did.
#[must_use]
pub fn rechazar(origen: Option<&str>, destino: Option<&str>) -> Option<String> {
    if let Some(e) = origen {
        if TERMINALES.contains(&relay_log::consultas::normalizar(e)) {
            return Some(format!(
                "el recibo está en «{e}»: solo se actualizan recibos abiertos"
            ));
        }
        if e == "delivered" && destino.is_some_and(|d| SIN_REGRESO.contains(&d)) {
            return Some(format!(
                "el recibo está en «delivered»: no regresa a «{}»",
                destino.unwrap_or("")
            ));
        }
    }
    if origen.is_none() && destino.is_none() {
        return Some("falta una entrega con commit".to_string());
    }
    if let Some(origenes) = destino.and_then(movibles) {
        if !origen.is_some_and(|e| origenes.contains(&e)) {
            let de = origen.unwrap_or("lanzado");
            return Some(format!(
                "transición {de} → {} no permitida",
                destino.unwrap_or("")
            ));
        }
    }
    None
}

fn head_de(directorio: &str) -> Option<String> {
    let salida = std::process::Command::new("git")
        .args(["-C", directorio, "rev-parse", "HEAD"])
        .output()
        .ok()?;
    salida
        .status
        .success()
        .then(|| String::from_utf8_lossy(&salida.stdout).trim().to_string())
}

/// Validate `cambio` against `vigente` and return the merged receipt.
pub fn aplicar(id: &str, vigente: Value, cambio: &Cambio) -> Result<Map<String, Value>, String> {
    if cambio.datos.contains_key("status") {
        return Err("proyectar_recibo: the state goes in `a`, not in the data".to_string());
    }
    let mut vigente = match vigente {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Some(foto) = &cambio.esperado {
        if &Value::Object(vigente.clone()) != foto {
            return Err(cambio.mensaje_cambio.clone().unwrap_or_else(|| {
                "el recibo cambió durante la transición; reintenta".to_string()
            }));
        }
    }
    let estado = vigente
        .get("status")
        .and_then(Value::as_str)
        .map(str::to_string);
    let a = cambio.a.as_deref();
    if let Some(motivo) = rechazar(estado.as_deref(), a) {
        return Err(motivo);
    }
    if a == Some("closed")
        // Python truthiness: `verified` is the integrated SHA (or `true`).
        && !vigente.get("verified").is_some_and(|v| match v {
            Value::Bool(b) => *b,
            Value::String(t) => !t.is_empty(),
            _ => false,
        })
        && cambio.datos.get("sin_merge") != Some(&Value::Bool(true))
    {
        return Err("pasar a closed sin retiro verificado no está permitido".to_string());
    }
    if a == Some("en_gate") && estado.as_deref() == Some("sin_entrega") {
        let head = vigente
            .get("directory")
            .and_then(Value::as_str)
            .and_then(head_de);
        if cambio.commit.is_none() || head != cambio.commit {
            return Err(
                "pasar a en_gate desde sin_entrega exige el commit del worktree del pedido"
                    .to_string(),
            );
        }
    }
    vigente
        .entry("id")
        .or_insert_with(|| Value::String(id.to_string()));
    if let Some(a) = a {
        vigente.insert("status".to_string(), Value::String(a.to_string()));
    }
    for clave in &cambio.quitar {
        vigente.remove(clave);
    }
    vigente.extend(cambio.datos.clone());
    Ok(vigente)
}

/// Apply `cambio` to the receipt of `id` while the caller holds the launch
/// lock: same read, compare-and-swap photo and projection as [`actualizar`]
/// without locking again (locking again in the same process deadlocks on
/// macOS). Callers without the lock use [`actualizar`].
pub fn actualizar_con(
    _guardia: &Guardia,
    root: &Path,
    id: &str,
    cambio: &Cambio,
    actor: &str,
) -> Result<Value, String> {
    let pid = PedidoId::nuevo(id).map_err(|e| format!("id inválido ({e})"))?;
    // FUENTE-UNICA-R4: without an explicit route, write back at the row's
    // current stage suffix (`.json` for a queued request, `.delivery` for
    // a delivered receipt), not always `.delivery`. Before the write cut
    // both files coexisted; with a single row, forcing `.delivery` would
    // hide a queued request from the queue enumeration. No row yet (new
    // receipt) keeps the `.delivery` default.
    let ruta = cambio.ruta.clone().unwrap_or_else(|| {
        relay_log::connect_if_present(&relay_log::ruta_db(root))
            .and_then(|base| relay_log::consultas::row_suffix(&base, pid.as_str()))
            .filter(|s| relay_log::proyectar_recibo::SUFIJOS.contains(&s.as_str()))
            .map(|s| root.join(".lanzar").join(format!("{}{s}", pid.as_str())))
            .unwrap_or_else(|| ruta_recibo(root, &pid))
    });
    let vigente = match &cambio.ruta {
        // Queue stages resolve their own path: the file is the receipt.
        Some(ruta) => std::fs::read_to_string(ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .unwrap_or(Value::Null),
        // The receipt path reads through the single fallback (`leer_recibo`):
        // a retry without a projected file still sees its native receipt,
        // so the compare-and-swap photo matches instead of refusing.
        None => leer_recibo(root, id).unwrap_or(Value::Null),
    };
    // CONS-MAQUINA R2: a write over an existing advanced receipt that
    // still has no stored projection (a legacy file/row the importer
    // never seeded) seeds that history first through the importer — the
    // only place the shortest-path derivation with its fill-ins still
    // lives — so the requested change then lands as exactly one typed
    // transition (or zero for a payload-only stamp) on the seeded state.
    // Queue-stage destinations never seed (a bare placeholder stays
    // payload-only), and with no pre-existing document there is nothing
    // to seed: the live write itself lands or fails closed genesis.
    let estado_previo = vigente
        .get("status")
        .and_then(Value::as_str)
        .map(str::to_string);
    let recibo = aplicar(id, vigente.clone(), cambio)?;
    let texto_ruta = ruta.display().to_string();
    let mut carga: Map<String, Value> = recibo
        .iter()
        .filter(|(k, _)| !k.starts_with('_'))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    carga.insert("id".to_string(), Value::String(id.to_string()));
    let sufijo = SUFIJOS
        .iter()
        .find(|s| texto_ruta.ends_with(*s))
        .copied()
        .unwrap_or("");
    carga.insert("_sufijo".to_string(), Value::String(sufijo.to_string()));
    carga.insert("_ruta".to_string(), Value::String(texto_ruta));
    let actor = recibo
        .get("por")
        .or_else(|| recibo.get("actor"))
        .and_then(Value::as_str)
        .unwrap_or(actor)
        .to_string();
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let ahora = Sistema.ahora();
    let ahora_txt = ahora.as_str().to_string();
    let estado_destino = recibo
        .get("status")
        .and_then(Value::as_str)
        .map(str::to_string);
    const ETAPAS_COLA: &[&str] = &["pending", "encolado", "bloqueado", "blocked", "launching"];
    const DESTINOS_SIN_SEMBRAR: &[&str] = &[
        "pending",
        "encolado",
        "bloqueado",
        "blocked",
        "launching",
        "superseded",
    ];
    // Seed when the pre-change receipt already stands at a launched stage,
    // or when there was no receipt document but the merged one carries the
    // full launch identity (branch/session/base-or-commit): both
    // are a launch the table never recorded, i.e. history. A bare queue
    // placeholder (no document, partial identity) never seeds.
    let previo_avanzado = estado_previo
        .as_deref()
        .is_some_and(|e| !ETAPAS_COLA.contains(&e));
    let identidad_completa = ["branch", "session"].iter().all(|clave| {
        recibo
            .get(*clave)
            .and_then(Value::as_str)
            .is_some_and(|t| !t.is_empty())
    }) && (recibo
        .get("base")
        .and_then(Value::as_str)
        .is_some_and(|t| !t.is_empty())
        || recibo
            .get("commit")
            .and_then(Value::as_str)
            .is_some_and(|t| !t.is_empty()));
    if (previo_avanzado || identidad_completa)
        && !DESTINOS_SIN_SEMBRAR.contains(&estado_destino.as_deref().unwrap_or(""))
        && matches!(relay_log::proyeccion::leer(&base, &pid), Ok(None))
    {
        let siembra = if previo_avanzado {
            vigente.clone()
        } else {
            Value::Object(recibo.clone())
        };
        let n_semilla = relay_log::consultas::next_event_id(&base).unwrap_or(1);
        relay_log::importar_recibo(
            &mut base,
            root,
            &pid,
            &siembra,
            &ahora_txt,
            &actor,
            &format!("relay-request.semilla/{id}#{n_semilla}"),
        )
        .map_err(|e| format!("projection of {id} failed: {e}"))?;
    }
    let siguiente: i64 = base
        .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |f| {
            f.get(0)
        })
        .unwrap_or(1);
    relay_log::registrar_recibo(
        &mut base,
        root,
        &pid,
        &Value::Object(carga),
        &ahora_txt,
        &actor,
        &format!("relay-request.recibo#{siguiente}"),
    )
    .map_err(|e| format!("projection of {id} failed: {e}"))
}

/// Apply `cambio` to the receipt of `id` under the launch lock and project
/// it. Callers that already hold the lock use [`actualizar_con`] with their
/// guard instead: locking again in the same process deadlocks on macOS.
pub fn actualizar(root: &Path, id: &str, cambio: &Cambio, actor: &str) -> Result<Value, String> {
    let guardia = crate::lineas_descarte::candado_lanzar(root)?;
    actualizar_con(&guardia, root, id, cambio, actor)
}
