//! Requeue rules of the merge queue (RUST-66 B): ports `reencolar_espera`,
//! `reencolar_rojo_de_base`, `reintentar` and `sin_resultados` from
//! `scripts/worktree/approvals.py`. Every mutation goes through the queue
//! lock ([`cola_io::con_bloqueo`]); git and the main-red book come in as
//! closures, so the rules stay pure.

use crate::cola::Entrada;
use crate::cola_io::{con_bloqueo, escribir, leer};
use crate::Error;
use relay_core::proceso::CAMPOS_DUENO;
use serde_json::Value;
use std::path::Path;

/// Gate detail with no JUnit: infrastructure, never a verdict.
pub const SIN_RESULTADOS: &str = "sin-resultados";

/// Epoch seconds before which a retry row must not be claimed
/// (GATE-FETCH-ESPERA): `reintentar` stamps it, `cola_io::claim` skips
/// rows still waiting, so a retry waits instead of chaining at once.
pub const NO_ANTES_DE: &str = "no_antes_de";

/// Backoff between queue retries in seconds, growing with the failures
/// the chain already has (GATE-FETCH-ESPERA): 10, 20, 40… capped at 300.
/// Pure, so tests assert the growth without sleeping.
#[must_use]
pub fn espera_reintento(reintentos_previos: u64) -> f64 {
    const BASE_S: f64 = 10.0;
    const TOPE_S: f64 = 300.0;
    (BASE_S * 2f64.powi(reintentos_previos.min(5) as i32)).min(TOPE_S)
}

/// Whether the row may be claimed now (GATE-FETCH-ESPERA): without a
/// retry wait ([`NO_ANTES_DE`]) it is due; with one, only once the wait
/// passed. Non-numeric or missing values stay due (fail-open: old rows
/// never wedge the queue).
#[must_use]
pub fn debida(pedido: &Entrada, ahora_ts: f64) -> bool {
    pedido
        .resto
        .get(NO_ANTES_DE)
        .and_then(Value::as_f64)
        .is_none_or(|t| t <= ahora_ts)
}

/// Whether the row failed for credentials and must not be retried
/// (GATE-FETCH-ESPERA): a `fetch-sin-credenciales` motive or detail in
/// the failed row means the single attempt already told the story. A
/// `pr-mergeada` detail (GATE-CANCELA-MERGEADA) neither: its PR is gone,
/// so a retry row would only churn the queue for a closed request.
#[must_use]
pub fn es_fallo_sin_reintento(pedido: &Entrada) -> bool {
    let motivo = texto(pedido, "motivo").unwrap_or("");
    let detalle = texto(pedido, "detalle").unwrap_or("");
    motivo.contains(relay_git::fusion::FETCH_SIN_CREDENCIALES)
        || detalle.contains(relay_git::fusion::FETCH_SIN_CREDENCIALES)
        || motivo.contains(crate::delivery::PR_MERGEADA)
        || detalle.contains(crate::delivery::PR_MERGEADA)
}

/// Keys a retry does not inherit from the interrupted row. The owner pids
/// ride in [`CAMPOS_DUENO`][relay_core::proceso::CAMPOS_DUENO], not here.
const NO_HEREDA: &[&str] = &[
    "inicio_ts",
    "inicio",
    "fin",
    "espera_s",
    "avisado_tope",
    "motivo",
    "detalle",
    "veredicto",
];

fn texto<'a>(p: &'a Entrada, k: &str) -> Option<&'a str> {
    p.resto
        .get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// The project of a row: `project` (Python writers) or `proyecto`.
#[must_use]
pub fn proyecto(p: &Entrada) -> &str {
    texto(p, "project").unwrap_or(&p.proyecto)
}

/// Whether the row's motive, detail or `causa` says the gate left no JUnit.
#[must_use]
pub fn sin_resultados(p: Option<&Entrada>, causa: &str) -> bool {
    let (motivo, detalle) = p.map_or(("", ""), |p| {
        (
            texto(p, "motivo").unwrap_or(""),
            texto(p, "detalle").unwrap_or(""),
        )
    });
    let todo = format!("{motivo} {detalle} {causa}");
    todo.contains(SIN_RESULTADOS) || todo.contains("sin resultados:")
}

/// `(pr, head, main)`: the key of the one infrastructure retry.
fn clave(p: &Entrada) -> (Option<u64>, String, String) {
    let head = p
        .head
        .clone()
        .filter(|h| !h.is_empty())
        .or_else(|| p.sha.clone())
        .unwrap_or_default();
    let main = texto(p, "main_sha")
        .or_else(|| texto(p, "gate_base"))
        .unwrap_or("")
        .to_string();
    (p.pr, head, main)
}

fn volver(p: &mut Entrada, main_sha: &str, ahora_ts: f64, ahora_iso: &str) {
    p.estado = "encolado".to_string();
    p.encolado_ts = ahora_ts;
    p.espera_main_sha = None;
    p.espera_tests.clear();
    p.resto.remove("espera");
    let id = p.id.clone();
    for (k, v) in [
        ("encolado", Value::from(ahora_iso)),
        ("reencolado_de", Value::from(id)),
        ("reencolado", Value::Bool(true)),
        ("reencolado_main_sha", Value::from(main_sha)),
        ("fin", Value::Null),
    ] {
        p.resto.insert(k.to_string(), v);
    }
}

/// MERGE-ROJO-DE-BASE: main moved past the base, the row goes back to the
/// queue once per main sha. Returns the ids requeued.
pub fn reencolar_rojo_de_base(
    gestion: &Path,
    id: &str,
    main_sha: &str,
    ahora_ts: f64,
    ahora_iso: &str,
) -> Result<Vec<String>, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let mut ids = Vec::new();
        for p in &mut filas {
            if p.id != id || texto(p, "reencolado_main_sha") == Some(main_sha) {
                continue;
            }
            volver(p, main_sha, ahora_ts, ahora_iso);
            ids.push(p.id.clone());
        }
        if !ids.is_empty() {
            escribir(gestion, &filas)?;
        }
        Ok(ids)
    })
}

/// Waiting rows whose main changed and no longer fails their tests go back
/// to the queue. `main_de(project)` is the current main sha (`None` skips the
/// row), `fallos_de_main(project)` the tests main fails today.
pub fn reencolar_espera(
    gestion: &Path,
    main_de: &dyn Fn(&str) -> Option<String>,
    fallos_de_main: &dyn Fn(&str) -> Vec<String>,
    ahora_ts: f64,
    ahora_iso: &str,
) -> Result<Vec<String>, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let mut ids = Vec::new();
        for p in &mut filas {
            if p.estado != "espera" {
                continue;
            }
            // FIRMA-REENCOLA-MERGE: a wait for a signature heals with the
            // signature (`reencolar_por_firma`), never with a main move.
            if p.resto.get("espera").and_then(Value::as_str) == Some(crate::cola::ESPERA_FIRMA) {
                continue;
            }
            let project = proyecto(p).to_string();
            let Some(sha) = main_de(&project).filter(|s| !s.is_empty()) else {
                continue;
            };
            if p.espera_main_sha.as_deref() == Some(sha.as_str()) {
                continue;
            }
            let rojos = fallos_de_main(&project);
            if p.espera_tests.iter().any(|t| rojos.contains(t)) {
                continue;
            }
            volver(p, &sha, ahora_ts, ahora_iso);
            ids.push(p.id.clone());
        }
        if !ids.is_empty() {
            escribir(gestion, &filas)?;
        }
        Ok(ids)
    })
}

/// Whether the row is itself a signature retry (M-93416): it descends
/// (`reencolado_de`) from a row already marked as requeued for its
/// signature ([`REENCOLADO_FIRMA`][crate::cola::REENCOLADO_FIRMA]).
#[must_use]
pub fn es_reintento_firma(pedidos: &[Entrada], id: &str) -> bool {
    let Some(fila) = pedidos.iter().find(|p| p.id == id) else {
        return false;
    };
    let Some(fuente) = fila.resto.get("reencolado_de").and_then(Value::as_str) else {
        return false;
    };
    pedidos.iter().any(|p| {
        p.id == fuente
            && p.resto
                .get(crate::cola::REENCOLADO_FIRMA)
                .and_then(Value::as_str)
                == Some(fila.id.as_str())
    })
}

/// Clone of a row queued again for its signature (FIRMA-REENCOLA-MERGE):
/// the failed run's fusion never rides along, the recipe stays behind.
/// `reencolado_de` is the finished row the retry descends from.
pub(crate) fn clonar_para_firma(
    fuente: &Entrada,
    seq: u64,
    reencolado_de: &str,
    ahora_ts: f64,
    ahora_iso: &str,
) -> Entrada {
    let mut nuevo = fuente.clone();
    for c in NO_HEREDA
        .iter()
        .chain(NO_HEREDA_FIRMA.iter())
        .chain(CAMPOS_DUENO.iter())
    {
        nuevo.resto.remove(*c);
    }
    nuevo.veredicto = None;
    nuevo.id = format!("G-{seq}");
    nuevo.seq = seq;
    nuevo.estado = "encolado".to_string();
    nuevo.encolado_ts = ahora_ts;
    nuevo.espera_main_sha = None;
    nuevo.espera_tests.clear();
    nuevo.reintentos = fuente.reintentos + 1;
    for (c, v) in [
        ("encolado", Value::from(ahora_iso)),
        ("reencolado_de", Value::from(reencolado_de)),
        ("reencolado", Value::Bool(true)),
    ] {
        nuevo.resto.insert(c.to_string(), v);
    }
    nuevo
}

/// An `interrumpido` row goes back once per `(pr, head, main)` as a new row;
/// a retry of a retry, a key already queued, or a credentials failure
/// (`fetch-sin-credenciales`: one attempt, never retried) gives `None`.
/// The new row waits [`espera_reintento`] seconds before it can be claimed
/// ([`NO_ANTES_DE`]), so a transient failure retries with growing waits
/// instead of chaining at once (GATE-FETCH-ESPERA).
pub fn reintentar(
    gestion: &Path,
    pedido: &Entrada,
    ahora_ts: f64,
    ahora_iso: &str,
) -> Result<Option<Entrada>, Error> {
    if pedido.estado != "interrumpido"
        || pedido.resto.get("reencolado").and_then(Value::as_bool) == Some(true)
        || es_fallo_sin_reintento(pedido)
    {
        return Ok(None);
    }
    let k = clave(pedido);
    let espera_s = espera_reintento(pedido.reintentos);
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        if filas.iter().any(|p| p.id != pedido.id && clave(p) == k) {
            return Ok(None);
        }
        let seq = filas.iter().map(|p| p.seq).max().unwrap_or(0) + 1;
        let mut nuevo = pedido.clone();
        for c in NO_HEREDA.iter().chain(CAMPOS_DUENO.iter()) {
            nuevo.resto.remove(*c);
        }
        nuevo.veredicto = None;
        nuevo.id = format!("G-{seq}");
        nuevo.seq = seq;
        nuevo.estado = "encolado".to_string();
        nuevo.encolado_ts = ahora_ts;
        nuevo.reintentos = pedido.reintentos + 1;
        for (c, v) in [
            ("encolado", Value::from(ahora_iso)),
            ("reencolado_de", Value::from(pedido.id.clone())),
            ("reencolado", Value::Bool(true)),
            ("main_sha", Value::from(k.2.clone())),
        ] {
            nuevo.resto.insert(c.to_string(), v);
        }
        nuevo
            .resto
            .insert(NO_ANTES_DE.into(), Value::from(ahora_ts + espera_s));
        nuevo
            .resto
            .insert("espera_reintento_s".into(), Value::from(espera_s));
        filas.push(nuevo.clone());
        escribir(gestion, &filas)?;
        Ok(Some(nuevo))
    })
}

/// What a fresh signature finds for its PR and head in the queue
/// (FIRMA-REENCOLA-MERGE): the newest un-requeued merge row of the head
/// decides, so one signature retries one failure and never resurrects a
/// red for another motive.
#[derive(Debug, Clone, PartialEq)]
pub enum FirmaFila {
    /// A wait or red for lack of signature went back to the queue: the new row id.
    Reencolada(String),
    /// A live merge row already covers this head: its run picks the
    /// signature up at its start, nothing is queued.
    Viva(String),
    /// A red row for another motive covers this head: the signature
    /// changes nothing, nothing is queued.
    RojaOtra(String),
    /// No merge row for this head: the caller runs the normal auto-merge.
    Nada,
}

/// Run products a signature retry never inherits: the failed run's fusion.
const NO_HEREDA_FIRMA: &[&str] = &[
    "espera",
    crate::cola::REENCOLADO_FIRMA,
    "fusion",
    "empujado",
    "base",
];

fn espera_firma(p: &Entrada) -> bool {
    p.resto.get("espera").and_then(Value::as_str) == Some(crate::cola::ESPERA_FIRMA)
}

fn rojo_falta_firma(p: &Entrada) -> bool {
    p.estado == "rojo"
        && p.resto
            .get("detalle")
            .and_then(Value::as_str)
            .is_some_and(crate::cola::falta_firma)
}

/// Looks at the newest merge row of `pr` over `head` and, when it waits or
/// failed for lack of the signature, queues it again as a new row in the
/// same step (no sweep). Every other case only reads: a live row keeps its
/// run, a red for another motive stays, and no row means no opinion.
pub fn reencolar_por_firma(
    gestion: &Path,
    pr: u64,
    head: &str,
    ahora_ts: f64,
    ahora_iso: &str,
) -> Result<FirmaFila, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let actual = filas
            .iter()
            .filter(|p| {
                p.tipo == "merge"
                    && p.pr == Some(pr)
                    && crate::cola::head_de(p) == Some(head)
                    && p.resto.get(crate::cola::REENCOLADO_FIRMA).is_none()
            })
            .max_by_key(|p| p.seq)
            .map(|p| p.id.clone());
        let Some(id) = actual else {
            return Ok(FirmaFila::Nada);
        };
        let Some(i) = filas.iter().position(|p| p.id == id) else {
            return Ok(FirmaFila::Nada);
        };
        let falla_ahora = filas[i].estado == "corriendo" && {
            let inicio = filas[i]
                .resto
                .get("inicio_ts")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            crate::cola::veredicto_de(&filas[i], inicio)
                .is_some_and(|(e, d)| e == "rojo" && crate::cola::falta_firma(&d))
        };
        if !espera_firma(&filas[i]) && !rojo_falta_firma(&filas[i]) && !falla_ahora {
            if crate::cola::VIVOS.contains(&filas[i].estado.as_str()) {
                return Ok(FirmaFila::Viva(id));
            }
            if filas[i].estado == "rojo" {
                return Ok(FirmaFila::RojaOtra(id));
            }
            return Ok(FirmaFila::Nada);
        }
        let seq = filas.iter().map(|p| p.seq).max().unwrap_or(0) + 1;
        let nuevo = clonar_para_firma(&filas[i], seq, &id, ahora_ts, ahora_iso);
        filas[i].resto.insert(
            crate::cola::REENCOLADO_FIRMA.to_string(),
            Value::from(nuevo.id.clone()),
        );
        filas.push(nuevo.clone());
        escribir(gestion, &filas)?;
        Ok(FirmaFila::Reencolada(nuevo.id))
    })
}
