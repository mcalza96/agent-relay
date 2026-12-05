//! Machine quota over live handles, with a fair share per project (RUST-51).
//!
//! Ports `core/records.py::puede_lanzar`: a machine-wide cap plus a fair
//! share (`tope / projects`). The quota counts the handles the supervisor
//! owns; pid files on disk only serve to adopt sessions on restart.
//! Every decision is a pure function, so the Python bridges and the unit
//! double answer the same without spawning anything.
#![forbid(unsafe_code)]

use std::collections::HashMap;

use serde_json::{json, Value};
use thiserror::Error;

/// Why a launch was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum Rechazo {
    /// The machine is full: `vivos/tope`.
    #[error("sin cupo de máquina ({vivos}/{tope})")]
    Lleno { vivos: usize, tope: usize },
    /// The fair share is full and another project with demand waits below it.
    #[error("parte justa llena ({propios}/{parte}) y {otro} espera")]
    ParteJusta {
        propios: usize,
        parte: String,
        otro: String,
    },
}

/// Live handles by session: the quota the supervisor counts.
#[derive(Debug, Default)]
pub struct Cupo {
    tope: usize,
    vivos: HashMap<String, String>,
}

impl Cupo {
    /// Quota for at most `tope` live handles machine-wide.
    pub fn nuevo(tope: usize) -> Self {
        Self {
            tope,
            vivos: HashMap::new(),
        }
    }

    /// Machine cap.
    pub fn tope(&self) -> usize {
        self.tope
    }

    /// Live handles right now.
    pub fn vivos(&self) -> usize {
        self.vivos.len()
    }

    /// Live handles of one project.
    pub fn vivos_de(&self, proyecto: &str) -> usize {
        self.vivos.values().filter(|p| *p == proyecto).count()
    }

    /// Counts so far, per project, for the fair-share decision.
    pub fn conteo(&self) -> HashMap<String, usize> {
        let mut conteo = HashMap::new();
        for proyecto in self.vivos.values() {
            *conteo.entry(proyecto.clone()).or_insert(0) += 1;
        }
        conteo
    }

    /// Takes one slot for `sesion`; errors when the machine is full.
    pub fn reservar(&mut self, sesion: &str, proyecto: &str) -> Result<(), Rechazo> {
        if self.vivos.len() >= self.tope {
            return Err(Rechazo::Lleno {
                vivos: self.vivos.len(),
                tope: self.tope,
            });
        }
        self.vivos.insert(sesion.to_string(), proyecto.to_string());
        Ok(())
    }

    /// Frees the slot of `sesion`; false when it held none.
    pub fn liberar(&mut self, sesion: &str) -> bool {
        self.vivos.remove(sesion).is_some()
    }
}

/// Fair share of one project: the cap split over the known projects.
pub fn parte_justa(tope: usize, proyectos: usize) -> f64 {
    if proyectos == 0 {
        tope as f64
    } else {
        tope as f64 / proyectos as f64
    }
}

/// `(puede, motivo)`: machine cap plus fair share, mirroring
/// `core/records.py::puede_lanzar`. `conteo` maps each known project to its
/// live handles; `demanda` tells which projects wait for a slot. `yo` must
/// be one of the counted projects; an unknown `yo` counts zero live.
pub fn puede_lanzar(
    tope: usize,
    conteo: &HashMap<String, usize>,
    yo: &str,
    demanda: &dyn Fn(&str) -> bool,
) -> (bool, Option<String>) {
    let total: usize = conteo.values().sum();
    if total >= tope {
        return (false, Some(format!("sin cupo de máquina ({total}/{tope})")));
    }
    let proyectos = conteo.len().max(1);
    let parte = parte_justa(tope, proyectos);
    let propios = conteo.get(yo).copied().unwrap_or(0);
    if (propios as f64) < parte {
        return (true, None);
    }
    for (otra, vivos) in conteo {
        if otra == yo {
            continue;
        }
        if (*vivos as f64) < parte && demanda(otra) {
            return (
                false,
                Some(format!(
                    "parte justa llena ({}/{}) y {otra} espera",
                    recorta(propios),
                    recorta_num(parte)
                )),
            );
        }
    }
    (true, None)
}

/// Shortest rendering of a count (`3`, not `3.0`), like the Python `f"{n:g}"`.
fn recorta(n: usize) -> String {
    n.to_string()
}

fn recorta_num(n: f64) -> String {
    if n == n.trunc() {
        format!("{}", n as u64)
    } else {
        format!("{n}")
    }
}

/// Bridge op `cupo.puede_lanzar`: same decision over a JSON payload.
///
/// Expects `{tope, conteo: {proyecto: n}, yo, demanda: [proyectos...]}` and
/// answers `{puede, razon|null}`.
pub fn op_puede_lanzar(payload: &Value) -> Result<Value, String> {
    let tope = payload.get("tope").and_then(Value::as_u64).unwrap_or(0) as usize;
    let mut conteo = HashMap::new();
    if let Some(mapa) = payload.get("conteo").and_then(Value::as_object) {
        for (proyecto, n) in mapa {
            conteo.insert(proyecto.clone(), n.as_u64().unwrap_or(0) as usize);
        }
    }
    let yo = payload.get("yo").and_then(Value::as_str).unwrap_or("");
    let espera: Vec<String> = payload
        .get("demanda")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let (puede, razon) = puede_lanzar(tope, &conteo, yo, &|otra| espera.iter().any(|e| e == otra));
    Ok(json!({"puede": puede, "razon": razon}))
}
