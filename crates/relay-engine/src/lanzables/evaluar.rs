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
    /// Declared files, normalized (`ruta_normal`).
    pub archivos: Vec<String>,
    /// `**Línea:**` declared in the ticket header, if any.
    pub linea_declarada: Option<String>,
    /// Whether the ticket file declares `estado: semilla`.
    pub semilla: bool,
    /// `(position, mother)` among the ids sharing its `**Madre:**`, if any.
    pub hijo: Option<(usize, String)>,
    /// The clash table restricted to this ticket's files: file → lines → tickets.
    pub solape: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    /// Clash with requests without a line: file → tickets.
    pub sin_linea: BTreeMap<String, Vec<String>>,
}

/// Everything the query reads: candidates plus the shared tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proyeccion {
    /// Candidates in board order.
    pub candidatos: Vec<Candidato>,
    /// Tickets closed for launching (`closed` rows, archived).
    pub cerrados: BTreeSet<String>,
    /// Terminal `dropped` rows: excluded from deps like `cerrados` (Python's
    /// `cerrados_lanzar`), but still reported as candidates when open.
    pub dropped: BTreeSet<String>,
    /// Managed mailboxes (`PM-…`).
    pub pms: Vec<String>,
    /// Open line → owning PM.
    pub duenos: BTreeMap<String, String>,
    /// Open line → integrated tickets.
    pub integrados: BTreeMap<String, BTreeSet<String>>,
    /// Open lines already holding five integrated requests.
    pub lineas_llenas: BTreeSet<String>,
    /// `registros por línea`: files that never clash nor freeze.
    pub registros_linea: BTreeSet<String>,
    /// Machine quota (`records.puede_lanzar`) resolved by the feeder.
    pub cupo: Cupo,
    /// Margin warnings by ticket (`frontera.txt` R5); informational only.
    pub alertas: BTreeMap<String, Vec<String>>,
}

/// Machine quota (`records.puede_lanzar`) resolved by the feeder.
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
    /// Declared files, sorted.
    pub files: Vec<String>,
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
}

/// The query: every candidate with its launch motive (`None` = launchable).
///
/// The order of checks mirrors `board/launchable.py::_evaluar_con_indice`:
/// «NO lanzar», open request, lane owner, previous part, deps, `espera:`,
/// freeze, clash, files. The quota applies last, over the launchable rows;
/// any quota reason starting with `sin cupo` reads exactly `sin cupo`
/// (the fair-share text survives intact), like `lanzables()` in Python.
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
    let tocados: BTreeSet<String> = c
        .archivos
        .iter()
        .filter(|a| !proyeccion.registros_linea.contains(a.as_str()))
        .cloned()
        .collect();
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
    let mut pm = pm_inicial;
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
        let (pendientes, cumpl) = espera(&c.espera);
        cumplidas = cumpl;
        if !deps.is_empty() {
            motivo = Some(Motivo::Dependencia { abiertas: deps });
        } else if let Some(primera) = pendientes.first().cloned() {
            motivo = Some(Motivo::Espera { detalle: primera });
        } else if let Some(texto) = c.congelado.clone() {
            motivo = Some(Motivo::Congelado { texto });
        } else {
            let choque: Vec<String> = tocados
                .iter()
                .filter(|a| {
                    c.solape.contains_key(a.as_str()) || c.sin_linea.contains_key(a.as_str())
                })
                .cloned()
                .collect();
            if !choque.is_empty() {
                let mut por_linea: BTreeMap<Option<String>, BTreeSet<String>> = BTreeMap::new();
                for a in &choque {
                    if let Some(lineas) = c.solape.get(a) {
                        for (nombre, tickets) in lineas {
                            por_linea
                                .entry(Some(nombre.clone()))
                                .or_default()
                                .extend(tickets.iter().cloned());
                        }
                    }
                    if let Some(otros) = c.sin_linea.get(a) {
                        por_linea
                            .entry(None)
                            .or_default()
                            .extend(otros.iter().cloned());
                    }
                }
                if por_linea.len() > 1 {
                    let mut nombres: Vec<String> = por_linea
                        .keys()
                        .map(|n| n.clone().unwrap_or_else(|| "sin línea".to_string()))
                        .collect();
                    nombres.sort_by(|a, b| {
                        (a == "sin línea", a.clone()).cmp(&(b == "sin línea", b.clone()))
                    });
                    motivo = Some(Motivo::SolapeLineas { lineas: nombres });
                } else if let Some((nombre, tickets)) = por_linea.into_iter().next() {
                    let integrados = nombre.as_deref().map_or_else(BTreeSet::new, |n| {
                        proyeccion.integrados.get(n).cloned().unwrap_or_default()
                    });
                    let espera: Vec<String> = tickets.difference(&integrados).cloned().collect();
                    if let Some(primero) = espera.iter().min().cloned() {
                        motivo = Some(Motivo::EsperaEnLinea {
                            ticket: primero,
                            linea: nombre,
                        });
                    } else if let Some(n) = nombre {
                        if proyeccion.lineas_llenas.contains(&n) {
                            motivo = Some(Motivo::LineaLlena { linea: n });
                        } else {
                            pm = proyeccion.duenos.get(&n).cloned().or(pm);
                        }
                    }
                }
            } else if c.archivos.is_empty() {
                motivo = Some(Motivo::SinArchivos);
            }
        }
    }
    let lanzable = motivo.is_none();
    Fila {
        ticket: c.ticket.clone(),
        pm,
        files: {
            let mut v = c.archivos.clone();
            v.sort();
            v
        },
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
    }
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
