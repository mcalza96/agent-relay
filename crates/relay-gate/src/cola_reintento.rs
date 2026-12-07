//! Requeue rules of the merge queue (RUST-66 B): ports `reencolar_espera`,
//! `reencolar_rojo_de_base`, `reintentar` and `sin_resultados` from
//! `scripts/worktree/approvals.py`. Every mutation goes through the queue
//! lock ([`cola_io::con_bloqueo`]); git and the main-red book come in as
//! closures, so the rules stay pure.

use crate::cola::Entrada;
use crate::cola_io::{con_bloqueo, escribir, leer};
use crate::Error;
use serde_json::Value;
use std::path::Path;

/// Gate detail with no JUnit: infrastructure, never a verdict.
pub const SIN_RESULTADOS: &str = "sin-resultados";

/// Keys a retry does not inherit from the interrupted row.
const NO_HEREDA: &[&str] = &[
    "inicio_ts",
    "inicio",
    "dueno",
    "drenador",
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

/// An `interrumpido` row goes back once per `(pr, head, main)` as a new row;
/// a retry of a retry, or a key already queued, gives `None`.
pub fn reintentar(
    gestion: &Path,
    pedido: &Entrada,
    ahora_ts: f64,
    ahora_iso: &str,
) -> Result<Option<Entrada>, Error> {
    if pedido.estado != "interrumpido"
        || pedido.resto.get("reencolado").and_then(Value::as_bool) == Some(true)
    {
        return Ok(None);
    }
    let k = clave(pedido);
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        if filas.iter().any(|p| p.id != pedido.id && clave(p) == k) {
            return Ok(None);
        }
        let seq = filas.iter().map(|p| p.seq).max().unwrap_or(0) + 1;
        let mut nuevo = pedido.clone();
        for c in NO_HEREDA {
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
        filas.push(nuevo.clone());
        escribir(gestion, &filas)?;
        Ok(Some(nuevo))
    })
}
