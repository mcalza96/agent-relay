//! Deadlines with a sleep-discounted monotonic clock.
//!
//! All decisions are pure over an injected `ahora`; effects (killing the
//! owner, writing the lease file) stay with the caller, so tests inject
//! fakes. Fired and escalated deadlines persist
//! in a state file: each deadline fires once and escalates once even when
//! the process restarts between ticks.

use serde::{Deserialize, Serialize};
use std::collections::{BinaryHeap, HashMap};
use std::path::Path;

use relay_core::reloj::{recortar, FuenteReposo};

/// A lease file: owner pid plus lease end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Arriendo {
    /// Owner pid.
    pub pid: i32,
    /// Lease end (epoch seconds).
    pub fin: f64,
}

impl Arriendo {
    /// Parses a lease file; `None` on missing, corrupt or shapeless content.
    ///
    /// A dict with an integer `pid` and a numeric `fin`; anything else is
    /// no lease.
    #[must_use]
    pub fn leer(camino: &Path) -> Option<Self> {
        let texto = std::fs::read_to_string(camino).ok()?;
        let valor: serde_json::Value = serde_json::from_str(&texto).ok()?;
        let mapa = valor.as_object()?;
        Some(Self {
            pid: mapa.get("pid")?.as_i64()? as i32,
            fin: mapa.get("fin")?.as_f64()?,
        })
    }
}

/// Lease decision: `None` respects the old flock; `false` is busy; `true` takes over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// No lease on record: the old flock rules.
    SinArriendo,
    /// A live lease is in force: busy.
    Vigente,
    /// Take over: expired or dead owner; the cause explains why.
    Relevo(Causa),
}

/// Why a takeover happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Causa {
    /// The lease end passed.
    Vencido,
    /// The owner is gone.
    DuenoMuerto,
}

impl Causa {
    /// Words of the `relevo` log line (`relevo g=N (causa)`).
    #[must_use]
    pub fn texto(self) -> &'static str {
        match self {
            Self::Vencido => "plazo vencido",
            Self::DuenoMuerto => "dueño muerto",
        }
    }
}

/// Pure lease decision: liveness arrives resolved, effects stay out.
///
/// The caller kills the expired live owner and writes the fresh lease;
/// the decision itself only reads the file content and the clock.
#[must_use]
pub fn decidir(arriendo: Option<&Arriendo>, ahora: f64, vivo: bool) -> Decision {
    let Some(actual) = arriendo else {
        return Decision::SinArriendo;
    };
    let vencido = ahora >= actual.fin;
    if !vencido && vivo {
        return Decision::Vigente;
    }
    Decision::Relevo(if vencido {
        Causa::Vencido
    } else {
        Causa::DuenoMuerto
    })
}

/// Extended end of my own lease, or `None` when it is no longer mine.
#[must_use]
pub fn renovar(
    arriendo: Option<&Arriendo>,
    yo: i32,
    fin: f64,
    ahora: f64,
    plazo_s: f64,
) -> Option<f64> {
    let actual = arriendo?;
    if actual.pid != yo || actual.fin != fin {
        return None;
    }
    Some(ahora + plazo_s)
}

/// A watched deadline: a lease file plus its sleep-discounted end.
#[derive(Debug, Clone, PartialEq)]
pub struct Plazo {
    /// Stable id (the lease file path, as given).
    pub id: String,
    /// End read from the file.
    pub fin_base: f64,
    /// Owner pid read from the file, when any.
    pub dueno: Option<i32>,
}

/// What a tick does with an expired deadline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Accion {
    /// The deadline expired: warn once.
    Vence(String),
    /// The owner still holds it: cut it once.
    Escala(String),
}

/// Deadline heap with once-only fire and escalation, across restarts.
#[derive(Debug, Default)]
pub struct Plazos {
    pendientes: BinaryHeap<PorVencer>,
    estado: HashMap<String, EstadoPlazo>,
}

/// Per-deadline memory, persisted between ticks and restarts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct EstadoPlazo {
    #[serde(default)]
    fin_base: f64,
    #[serde(default)]
    dormido_s: f64,
    #[serde(default)]
    avisado: bool,
    #[serde(default)]
    escalado: bool,
}

#[derive(Debug, PartialEq)]
struct PorVencer {
    fin: f64,
    id: String,
}

impl Eq for PorVencer {}

impl PartialOrd for PorVencer {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PorVencer {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Reversed: the heap pops the earliest end first.
        other
            .fin
            .partial_cmp(&self.fin)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| self.id.cmp(&other.id))
    }
}

impl Plazos {
    /// Empty heap; persisted state enters with [`Plazos::cargar`].
    #[must_use]
    pub fn nuevos() -> Self {
        Self::default()
    }

    /// Loads persisted fire/escalation memory; missing or corrupt is empty.
    #[must_use]
    pub fn cargar(camino: &Path) -> Self {
        let mut plazos = Self::nuevos();
        let Ok(texto) = std::fs::read_to_string(camino) else {
            return plazos;
        };
        if let Ok(estado) = serde_json::from_str::<HashMap<String, EstadoPlazo>>(&texto) {
            plazos.estado = estado;
        }
        plazos
    }

    /// Saves fire/escalation memory atomically (temp file plus rename).
    pub fn guardar(&self, camino: &Path) -> Result<(), String> {
        let texto = serde_json::to_string(&self.estado).map_err(|e| e.to_string())?;
        relay_core::fs::write_atomic(camino, texto).map_err(|e| e.to_string())
    }

    /// Registers the leases seen on disk; drops the ones gone.
    ///
    /// A rewritten lease (another end) is a new deadline: its fire and
    /// escalation memory resets, exactly like a fresh lease.
    pub fn registrar(&mut self, vistos: Vec<Plazo>) {
        self.pendientes.clear();
        let mut vivos = HashMap::new();
        for plazo in vistos {
            let entrada = self.estado.entry(plazo.id.clone()).or_default();
            if entrada.fin_base != plazo.fin_base {
                *entrada = EstadoPlazo {
                    fin_base: plazo.fin_base,
                    ..EstadoPlazo::default()
                };
            }
            vivos.insert(plazo.id.clone(), entrada.clone());
            self.pendientes.push(PorVencer {
                fin: entrada.fin_base + entrada.dormido_s,
                id: plazo.id,
            });
        }
        self.estado = vivos;
    }

    /// Adds sleep between ticks to every watched deadline (monotonic clock).
    pub fn descontar_reposo(&mut self, desde: f64, hasta: f64, fuente: &dyn FuenteReposo) {
        let dormido: f64 = recortar(&fuente.intervalos(desde, hasta), desde, hasta)
            .iter()
            .map(|(ini, fin)| fin - ini)
            .sum();
        if dormido > 0.0 {
            for entrada in self.estado.values_mut() {
                entrada.dormido_s += dormido;
            }
            let monton: Vec<PorVencer> = self
                .pendientes
                .drain()
                .map(|mut p| {
                    if let Some(e) = self.estado.get(&p.id) {
                        p.fin = e.fin_base + e.dormido_s;
                    }
                    p
                })
                .collect();
            self.pendientes.extend(monton);
        }
    }

    /// Shifts every watched deadline by an explicit span (MAQUINA-DESPIERTA):
    /// the wall-clock jump between two ticks minus what the sleep source
    /// already discounted. Same mechanics as [`Plazos::descontar_reposo`].
    pub fn shift(&mut self, span_s: f64) {
        if span_s <= 0.0 {
            return;
        }
        for entrada in self.estado.values_mut() {
            entrada.dormido_s += span_s;
        }
        let monton: Vec<PorVencer> = self
            .pendientes
            .drain()
            .map(|mut p| {
                if let Some(e) = self.estado.get(&p.id) {
                    p.fin = e.fin_base + e.dormido_s;
                }
                p
            })
            .collect();
        self.pendientes.extend(monton);
    }

    /// Fires what expired: each id warns once and escalates once, ever.
    pub fn tick(&mut self, ahora: f64) -> Vec<Accion> {
        let mut acciones = Vec::new();
        while let Some(cabeza) = self.pendientes.peek() {
            if cabeza.fin > ahora {
                break;
            }
            let id = self.pendientes.pop().map(|p| p.id).unwrap_or_default();
            let Some(entrada) = self.estado.get_mut(&id) else {
                continue;
            };
            if !entrada.avisado {
                entrada.avisado = true;
                acciones.push(Accion::Vence(id.clone()));
            }
            if !entrada.escalado {
                entrada.escalado = true;
                acciones.push(Accion::Escala(id));
            }
        }
        acciones
    }

    /// Marks the deadline `id` ending at `fin_base` as already fired and
    /// escalated, so the next [`Plazos::tick`] over the same end stays
    /// silent (REINTENTO-A-SU-HORA: the motor's wait between full passes
    /// wakes a retry deadline early and must not wake it twice). A stored
    /// older end is superseded by this one: the entry resets to the new
    /// end with no accumulated sleep, as [`Plazos::registrar`] does for a
    /// rewritten lease, and is then marked fired. A stored newer end is
    /// left untouched, still waiting to fire on its own. The heap is not
    /// touched; callers load fresh state and `registrar` rebuilds it.
    pub fn marcar_vencido(&mut self, id: &str, fin_base: f64) {
        let entrada = self.estado.entry(id.to_string()).or_default();
        if entrada.fin_base > fin_base {
            return;
        }
        if entrada.fin_base < fin_base {
            *entrada = EstadoPlazo {
                fin_base,
                avisado: true,
                escalado: true,
                ..EstadoPlazo::default()
            };
            return;
        }
        entrada.fin_base = fin_base;
        entrada.avisado = true;
        entrada.escalado = true;
    }
}
