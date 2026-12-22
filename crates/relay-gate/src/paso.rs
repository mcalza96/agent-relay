#![forbid(unsafe_code)]
//! GATE-PASO: the queue moves by events, no process waits on it.
//!
//! One step claims every queued row the slots allow and launches its child
//! detached, then returns. It runs when a row is queued, when a child
//! finishes (the child itself calls it) and on each motor pass as the
//! backstop: `relay_engine_entrega::gate_respaldo` re-wakes the drainer (`relay
//! gate_cola paso <gestion>`, detached) whenever a row sits idle, so a
//! dead, hung or slow child never stalls the queue with no bound. Nothing
//! loops, sleeps or polls: with no gate running the queue costs nothing.
//! The launcher is injected so tests never spawn.

use std::path::Path;

use serde_json::Value;

use relay_core::proceso::{duenos, Duenos};

use crate::cola::Entrada;
use crate::cola_io;
use crate::Error;

/// Suites at once when the machine config sets none.
pub const CONCURRENCIA_DEFECTO: usize = 2;
/// Extra delivery lane when the machine config sets none.
pub const CARRIL_DEFECTO: i64 = 1;

/// Slots of one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cupo {
    /// Suites at once.
    pub concurrencia: usize,
    /// Extra lane reserved for deliveries.
    pub carril: usize,
    /// Deliveries before merges (high load).
    pub entregas_primero: bool,
}

impl Cupo {
    /// The configured slots, narrowed to one suite with deliveries first
    /// when the 1-minute load exceeds the CPU count (GATE-ADMISION-CARGA).
    ///
    /// The delivery lane stays open under load (CARRIL-CON-CARGA): the load
    /// average counts every process on the machine (devs compiling, other
    /// projects, the OS), so closing the lane on it left a 5-minute delivery
    /// waiting behind a 17-minute merge all day. Heavy phases are already
    /// capped machine-wide by the heavy slots, so the lane adds no load the
    /// machine cap does not allow.
    #[must_use]
    pub fn con_carga(concurrencia: usize, carril: usize, carga: Option<f64>, cpus: usize) -> Self {
        let alta = carga.is_some_and(|c| c > cpus.max(1) as f64);
        if alta {
            Cupo {
                concurrencia: 1,
                carril,
                entregas_primero: true,
            }
        } else {
            Cupo {
                concurrencia: concurrencia.max(1),
                carril,
                entregas_primero: false,
            }
        }
    }
}

/// `[topes]` of the machine `config.toml` under `casa`: `(concurrencia,
/// carril)`. Missing file, table, key or a bad value: the defaults (the
/// same rule `core.thresholds` applies).
#[must_use]
pub fn topes(casa: &Path) -> (usize, usize) {
    let tabla = std::fs::read_to_string(casa.join("config.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("topes").and_then(toml::Value::as_table).cloned());
    let entero = |k: &str| {
        tabla
            .as_ref()
            .and_then(|t| t.get(k))
            .and_then(toml::Value::as_integer)
    };
    let concurrencia = entero("gate_concurrencia")
        .filter(|n| *n >= 1)
        .map_or(CONCURRENCIA_DEFECTO, |n| n as usize);
    let carril = crate::carriles::cupo(entero("gate_carril_entrega"), CARRIL_DEFECTO) as usize;
    (concurrencia, carril)
}

/// Launches the child of a claimed row; returns its pid. Runs under the
/// queue lock, so an implementation never takes it.
pub trait Lanzador {
    /// Starts `gate_cola ejecutar <gestion> <id>` detached.
    fn lanzar(&mut self, gestion: &Path, fila: &Entrada) -> Result<u32, String>;
}

/// What one step did: rows launched (`id`, pid) and rows it could not
/// launch (`id`, reason). An unlaunched row stays `corriendo` with no live
/// owner, so the orphan harvest retries it once and then tells the PM.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Paso {
    /// Rows whose child started.
    pub lanzados: Vec<(String, u32)>,
    /// Rows whose child could not start.
    pub fallidos: Vec<(String, String)>,
}

/// A claimed `entrega` row whose receipt is already final leaves at once
/// (VIGIA-SIN-FALSO-CAIDO): a `closed` (or otherwise final) receipt accepts
/// no final transition, so running the phases only burns the slot (G-3929
/// held it 28 min to end "el recibo está en «closed»"). The caller closes
/// the row with this reason and starts no child, so its log stays empty.
/// Only `entrega` rows naming their request and root answer; anything else
/// — and a missing or unreadable receipt — passes through, failing open
/// exactly as today.
#[must_use]
pub fn final_receipt(fila: &Entrada) -> Option<String> {
    if fila.tipo != "entrega" {
        return None;
    }
    let id = fila
        .resto
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let root = fila
        .resto
        .get("root")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let recibo = relay_log::receipt_at(Path::new(root), id)?;
    let estado = recibo.get("status").and_then(Value::as_str).unwrap_or("");
    if !relay_log::consultas::es_final(estado) {
        return None;
    }
    Some(format!(
        "el recibo está en «{estado}»: no acepta la transición final; la fila sale sin correr fases"
    ))
}

/// Claims and launches until no slot or no queued row is left.
///
/// `yo` is this step's pid: it owns a claimed row only until the child's
/// pid is written, so the row never looks orphaned in between.
pub fn paso(
    gestion: &Path,
    cupo: Cupo,
    lanzador: &mut dyn Lanzador,
    yo: i64,
) -> Result<Paso, Error> {
    let mut hecho = Paso::default();
    while let Some(fila) = cola_io::claim(
        gestion,
        cupo.concurrencia,
        cupo.carril,
        cupo.entregas_primero,
        yo,
    )? {
        if let Some(motivo) = final_receipt(&fila) {
            let inicio_ts = fila
                .resto
                .get("inicio_ts")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            cola_io::con_bloqueo(gestion, || {
                let mut filas = cola_io::leer(gestion)?;
                crate::cola_estado::terminar(
                    &mut filas,
                    &fila.id,
                    "error",
                    Some(motivo.clone()),
                    inicio_ts,
                );
                cola_io::escribir(gestion, &filas)?;
                Ok(())
            })?;
            hecho.fallidos.push((fila.id, motivo));
            continue;
        }
        match cola_io::lanzar_con_dueno(gestion, &fila.id, || lanzador.lanzar(gestion, &fila))? {
            Ok(pid) => {
                hecho.lanzados.push((fila.id, pid));
            }
            Err(motivo) => {
                hecho.fallidos.push((fila.id, motivo));
                break;
            }
        }
    }
    Ok(hecho)
}

/// Orphan rescue (SWEEP-OFF): `corriendo` rows with no live owner.
///
/// The periodic sweep used to run this (`reclamar_huerfanos`); the native
/// step does it now, before claiming, so a killed child stops wedging its
/// concurrency slot. A row carrying its run's verdict closes on it; any
/// other orphan goes back to `interrumpido`, the book harvest lifts what
/// the book already judged, and each orphan retries once per
/// `(pr, head, main)`. Returns `(id, what)` per rescued row. PM notices
/// stay with the queue readers: an unretried orphan keeps its `motivo`.
pub fn rescatar(
    gestion: &Path,
    ahora_ts: f64,
    ahora_iso: &str,
) -> Result<Vec<(String, String)>, Error> {
    let (muertos, reencoladas): (Vec<String>, Vec<String>) = cola_io::con_bloqueo(gestion, || {
        let mut filas = cola_io::leer(gestion)?;
        let mut muertos = Vec::new();
        let mut reencoladas = Vec::new();
        for i in 0..filas.len() {
            // NR-FILA-SIN-DUENO-UNICA: one owner rule; Vivo keeps the row,
            // Muertos | SinPid rescues it, exactly as before.
            if filas[i].estado != "corriendo"
                || duenos(&Value::Object(filas[i].resto.clone())) == Duenos::Vivo
            {
                continue;
            }
            let inicio = filas[i]
                .resto
                .get("inicio_ts")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            if let Some((estado, detalle)) = crate::cola::veredicto_de(&filas[i], inicio) {
                let id = filas[i].id.clone();
                // M-93380: the signature may have landed mid-run, after the
                // signer saw the row alive. When this finish is red for lack
                // of it, a recorded signature for the row's PR and head
                // requeues the row at once instead of waiting for a wake-up
                // that never comes.
                let (pr, head) = (
                    filas[i].pr,
                    crate::cola::head_de(&filas[i]).map(str::to_string),
                );
                let firma = pr.zip(head).is_some_and(|(pr, head)| {
                    !head.is_empty() && cola_io::hay_firma(gestion, pr, &head)
                });
                let firma_ahora = firma.then_some((ahora_ts, ahora_iso));
                if let Some(termino) = crate::cola_estado::terminar_con_firma(
                    &mut filas,
                    &id,
                    &estado,
                    Some(detalle),
                    inicio,
                    firma_ahora,
                ) {
                    reencoladas.extend(termino.reencolada.map(|j| filas[j].id.clone()));
                }
            } else {
                filas[i].estado = "interrumpido".to_string();
                filas[i]
                    .resto
                    .insert("fin".into(), Value::from(ahora_iso.to_string()));
                filas[i].resto.insert(
                    "motivo".into(),
                    Value::from("worker muerto a mitad de corrida"),
                );
                filas[i].resto.insert(
                    "detectado_por".into(),
                    Value::from(format!("gate_cola paso pid {}", std::process::id())),
                );
            }
            muertos.push(filas[i].id.clone());
        }
        if !muertos.is_empty() {
            cola_io::escribir(gestion, &filas)?;
        }
        Ok((muertos, reencoladas))
    })?;
    if muertos.is_empty() {
        return Ok(Vec::new());
    }
    // GATE-COSECHA over the rows just interrupted: a registered verdict for
    // the exact tree lifts the stale row.
    let _ = cola_io::cosechar(gestion)?;
    let mut hechos = Vec::new();
    for id in muertos {
        let fila = cola_io::leer(gestion)?.into_iter().find(|p| p.id == id);
        let Some(fila) = fila else {
            continue;
        };
        if fila.estado != "interrumpido" {
            hechos.push((id, fila.estado));
            continue;
        }
        match crate::cola_reintento::reintentar(gestion, &fila, ahora_ts, ahora_iso)? {
            Some(nuevo) => hechos.push((nuevo.id.clone(), "encolado".to_string())),
            None => hechos.push((id, "interrumpido".to_string())),
        }
    }
    for id in reencoladas {
        hechos.push((id, "encolado".to_string()));
    }
    Ok(hechos)
}

/// Log of a row's child: named by the root of its retry chain so a retry
/// appends to the same file (GATE-STDERR-HIJO).
#[must_use]
pub fn nombre_log(fila: &Entrada) -> String {
    let sha = fila
        .sha
        .as_deref()
        .filter(|s| !s.is_empty())
        .map_or("sin-sha", |s| &s[..s.len().min(12)]);
    let raiz = fila
        .resto
        .get("reencolado_de")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&fila.id);
    format!("{sha}-{raiz}.log")
}
