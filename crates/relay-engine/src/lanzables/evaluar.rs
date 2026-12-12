//! Candidate projection tables and the pure launch query (`evaluar`).

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use super::deps::{deps_crudos, deps_fila, pm_de_lane, sin_lanzar};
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
    /// `**Línea:**` declared in the ticket header, if any.
    pub linea_declarada: Option<String>,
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
    /// Managed mailboxes (`PM-…`).
    pub pms: Vec<String>,
    /// Open line → owning PM.
    pub duenos: BTreeMap<String, String>,
    /// Open line → integrated tickets.
    pub integrados: BTreeMap<String, BTreeSet<String>>,
    /// `registros por línea`: files that never clash nor freeze.
    pub registros_linea: BTreeSet<String>,
    /// Machine quota resolved by the feeder.
    pub cupo: Cupo,
    /// Margin warnings by ticket (`frontera.txt` R5); informational only.
    pub alertas: BTreeMap<String, Vec<String>>,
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
    /// Owning PM (or the clashing line owner); `None` without a lane owner.
    pub pm: Option<String>,
    /// `None` means launchable now.
    pub motivo: Option<String>,
    /// `**Línea:**` declared in the ticket header.
    pub linea: Option<String>,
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
/// The order of checks: «NO lanzar», open request, lane owner, previous part, deps, `espera:`,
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
    let pm_inicial = pm_de_lane(&c.lane, &proyeccion.pms);
    let linea_pm = pm_inicial.as_ref().and_then(|pm| {
        proyeccion
            .duenos
            .iter()
            .filter(|(_, d)| *d == pm)
            .map(|(n, _)| n)
            .min()
            .cloned()
    });
    let pm = pm_inicial;
    let mut motivo: Option<Motivo> = None;
    let mut cumplidas: Vec<String> = Vec::new();
    if let Some(m) = motivo_orden(c) {
        motivo = Some(m);
    } else if sin_lanzar(&c.celdas) {
        motivo = Some(Motivo::NoLanzar);
    } else if let Some(id) = c.pedido_abierto.clone() {
        motivo = Some(Motivo::PedidoAbierto { id });
    } else if pm.is_none() {
        motivo = Some(Motivo::SinPm);
    } else if let Some(siguiente) = c.parte_anterior.clone() {
        motivo = Some(Motivo::ParteAnterior { siguiente });
    } else {
        let cerradas = cerradas_para(proyeccion, linea_pm.as_deref());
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
    let espera_ajena = espera_ajena(proyeccion, c, linea_pm.as_deref());
    Fila {
        ticket: c.ticket.clone(),
        pm,
        motivo: motivo.map(|m| m.texto()),
        linea: c.linea_declarada.clone(),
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
fn espera_ajena(proyeccion: &Proyeccion, c: &Candidato, linea_pm: Option<&str>) -> bool {
    if sin_lanzar(&c.celdas) || c.parte_anterior.is_some() || c.congelado.is_some() {
        return true;
    }
    let cerradas = cerradas_para(proyeccion, linea_pm);
    if !deps_fila(&c.depende, &c.ticket, &cerradas).is_empty()
        || c.declarada
            .iter()
            .any(|d| !cerradas.contains(d) && d != &c.ticket)
    {
        return true;
    }
    !espera(&c.espera).0.is_empty()
}

/// Tickets closed for a candidate: shared `cerrados` plus the ones integrated
/// in its own open line (PREDECESOR-EN-LINEA).
fn cerradas_para(proyeccion: &Proyeccion, linea: Option<&str>) -> BTreeSet<String> {
    let mut cerradas = proyeccion.cerrados.clone();
    cerradas.extend(proyeccion.dropped.iter().cloned());
    if let Some(n) = linea {
        if let Some(ts) = proyeccion.integrados.get(n) {
            cerradas.extend(ts.iter().cloned());
        }
    }
    cerradas
}
