//! Candidate projection tables and the pure launch query (`evaluar`).

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use super::deps::{deps_crudos, deps_fila, sin_lanzar};
use super::espera::{espera, Espera};
use super::motivo::Motivo;

/// One candidate row: an `open`/`pending` board row with resolved inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidato {
    /// Ticket id (`T123`, `RUST-52`, …).
    pub ticket: String,
    /// Raw lane cell (`pm/ejecutable`, `PM-rust`, …).
    pub lane: String,
    /// Ids from the ticket file's `**Depende de:**` (the STATUS cell is
    /// not the only source); `#[serde(default)]` keeps older projections
    /// readable.
    #[serde(default)]
    pub declarada: Vec<String>,
    /// Raw `Depends on` cell (deps + `espera:`/`al-cumplirse:` fields).
    pub depende: String,
    /// Joined row cells, for the «NO lanzar» mark scan.
    pub celdas: String,
    /// Id of the open request for this ticket, if any.
    pub pedido_abierto: Option<String>,
    /// Previous part not integrated yet (`siguiente_parte`), if any.
    pub parte_anterior: Option<String>,
    /// Resolved `espera:` conditions (fulfilled ones still listed).
    pub espera: Vec<Espera>,
    /// `al-cumplirse:avisar:PM-x` target, if any.
    pub avisar: Option<String>,
    /// Freeze rejection text (`lecturas.congelado`), if any.
    pub congelado: Option<String>,
    /// Whether the ticket file declares `estado: semilla`.
    pub semilla: bool,
    /// `(position, mother)` among the ids sharing its `**Madre:**`, if any.
    pub hijo: Option<(usize, String)>,
}

/// Everything the query reads: candidates plus the shared tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proyeccion {
    /// Candidates in board order.
    pub candidatos: Vec<Candidato>,
    /// Tickets closed for launching (`closed` rows, archived).
    pub cerrados: BTreeSet<String>,
    /// Terminal `dropped` rows: excluded from deps like `cerrados`, but
    /// still reported as candidates when open.
    pub dropped: BTreeSet<String>,
    /// Machine quota resolved by the feeder.
    pub cupo: Cupo,
    /// Margin warnings by ticket (`frontera.txt` R5); informational only.
    pub alertas: BTreeMap<String, Vec<String>>,
}

impl Proyeccion {
    /// Tickets closed for dependency filtering: written closed, archived,
    /// integrated, plus the dropped ones (a dropped ticket is no work).
    #[must_use]
    pub fn cerradas_para(&self) -> BTreeSet<String> {
        let mut cerradas = self.cerrados.clone();
        cerradas.extend(self.dropped.iter().cloned());
        cerradas
    }
}

/// How a ticket stands for an order waiting on it (a dependency).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Still work: the waiting order keeps waiting.
    Open,
    /// Integrated (merge): the waiting order may launch.
    Closed,
    /// Discarded or dropped: nothing will integrate, the supervisor decides.
    Discarded,
}

/// Machine quota resolved by the feeder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cupo {
    /// Whether the machine (and fair share) still admits launches.
    pub puede: bool,
    /// Reason when shut (`sin cupo…`, fair-share text, …).
    pub motivo: Option<String>,
}

/// One evaluated row: the exact `lanzables()` dict as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fila {
    /// Ticket id.
    pub ticket: String,
    /// No holder: the lane is a grouping, not an owner. Kept as `None` for
    /// the readers that still ask (they fall back to the technical role).
    pub pm: Option<String>,
    /// `None` means launchable now.
    pub motivo: Option<String>,
    /// Hitos notice target, only when launchable.
    pub avisar: Option<String>,
    /// Fulfilled conditions, only when launchable.
    pub cumplidas: Vec<String>,
    /// Margin warnings (`frontera.txt` R5); informational only.
    pub alertas: Vec<String>,
    /// The ticket waits on something its lane PM cannot move: an open or
    /// declared dependency, an earlier part, an `espera:` condition, a
    /// freeze or a «NO lanzar» row. The board commitment does not escalate
    /// a wait (12-12: FUENTE-UNICA-S7, a seed behind S6 in flight).
    #[serde(skip)]
    pub espera_ajena: bool,
}

/// The query: every candidate with its launch motive (`None` = launchable).
///
/// The order of checks: «NO lanzar», open request, previous part, deps, `espera:`,
/// freeze. The quota applies last, over the launchable rows;
/// any quota reason starting with `sin cupo` reads exactly `sin cupo`
/// (the fair-share text survives intact).
#[must_use]
pub fn evaluar(proyeccion: &Proyeccion) -> Vec<Fila> {
    let mut filas = evaluar_sin_cupo(proyeccion);
    if !proyeccion.cupo.puede {
        if let Some(texto) = proyeccion.cupo.motivo.clone() {
            let texto = if texto.starts_with("sin cupo") {
                "sin cupo".to_string()
            } else {
                texto
            };
            for fila in &mut filas {
                if fila.motivo.is_none() {
                    fila.motivo = Some(texto.clone());
                    fila.avisar = None;
                    fila.cumplidas.clear();
                }
            }
        }
    }
    filas
}

/// The query without the machine quota (`_evaluar_sin_cupo`): the demand
/// writer and the panel need every row before the last filter.
#[must_use]
pub fn evaluar_sin_cupo(proyeccion: &Proyeccion) -> Vec<Fila> {
    proyeccion
        .candidatos
        .iter()
        .map(|c| evaluar_uno(proyeccion, c))
        .collect()
}

/// The seed/out-of-order motive (`None` when the ticket may launch): the
/// same rule as [`crate::launch_check::rechazo_orden`], over the gathered
/// candidate (`retry` never applies here: `lanzables` only lists motives).
fn motivo_orden(c: &Candidato) -> Option<Motivo> {
    if c.semilla {
        return Some(Motivo::Semilla {
            ticket: c.ticket.clone(),
        });
    }
    let (n, madre) = c.hijo.clone()?;
    if n > 1 && deps_crudos(&c.depende, &c.ticket).is_empty() {
        return Some(Motivo::HijoSinOrden {
            ticket: c.ticket.clone(),
            n,
            madre,
        });
    }
    None
}

#[allow(clippy::too_many_lines)]
fn evaluar_uno(proyeccion: &Proyeccion, c: &Candidato) -> Fila {
    let mut motivo: Option<Motivo> = None;
    let mut cumplidas: Vec<String> = Vec::new();
    if let Some(m) = motivo_orden(c) {
        motivo = Some(m);
    } else if sin_lanzar(&c.celdas) {
        motivo = Some(Motivo::NoLanzar);
    } else if let Some(id) = c.pedido_abierto.clone() {
        motivo = Some(Motivo::PedidoAbierto { id });
    } else if let Some(siguiente) = c.parte_anterior.clone() {
        motivo = Some(Motivo::ParteAnterior { siguiente });
    } else {
        let cerradas = proyeccion.cerradas_para();
        let deps = deps_fila(&c.depende, &c.ticket, &cerradas);
        // Declared in the ticket file but not in the STATUS cell: the
        // discrepancy itself blocks, with its own motive (never silence).
        let declaradas: Vec<String> = c
            .declarada
            .iter()
            .filter(|d| !cerradas.contains(*d) && !deps.contains(*d) && *d != &c.ticket)
            .cloned()
            .collect();
        let (pendientes, cumpl) = espera(&c.espera);
        cumplidas = cumpl;
        if !deps.is_empty() {
            motivo = Some(Motivo::Dependencia { abiertas: deps });
        } else if !declaradas.is_empty() {
            motivo = Some(Motivo::DependenciaDeclarada {
                abiertas: declaradas,
            });
        } else if let Some(primera) = pendientes.first().cloned() {
            motivo = Some(Motivo::Espera { detalle: primera });
        } else if let Some(texto) = c.congelado.clone() {
            motivo = Some(Motivo::Congelado { texto });
        }
    }
    let lanzable = motivo.is_none();
    let espera_ajena = espera_ajena(proyeccion, c);
    Fila {
        ticket: c.ticket.clone(),
        pm: None,
        motivo: motivo.map(|m| m.texto()),
        avisar: if lanzable {
            Some(c.avisar.clone().unwrap_or_default())
        } else {
            None
        },
        cumplidas: if lanzable { cumplidas } else { Vec::new() },
        alertas: proyeccion
            .alertas
            .get(&c.ticket)
            .cloned()
            .unwrap_or_default(),
        espera_ajena,
    }
}

/// Whether `c` waits on something outside its lane PM (see
/// [`Fila::espera_ajena`]). Evaluated apart from the motive order: a seed
/// whose dependencies are still open waits too, though its motive reads
/// `semilla`.
fn espera_ajena(proyeccion: &Proyeccion, c: &Candidato) -> bool {
    if sin_lanzar(&c.celdas) || c.parte_anterior.is_some() || c.congelado.is_some() {
        return true;
    }
    let cerradas = proyeccion.cerradas_para();
    if !deps_fila(&c.depende, &c.ticket, &cerradas).is_empty()
        || c.declarada
            .iter()
            .any(|d| !cerradas.contains(d) && d != &c.ticket)
    {
        return true;
    }
    !espera(&c.espera).0.is_empty()
}
