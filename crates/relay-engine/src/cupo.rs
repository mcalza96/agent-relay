//! Machine quota over live handles, with a fair share per project (RUST-51).
//!
//! Ports `core/records.py::puede_lanzar`: a machine-wide cap plus a fair
//! share (`tope / projects`). The quota counts the handles the supervisor
//! owns; pid files on disk only serve to adopt sessions on restart.
//! Every decision is a pure function, so the Python bridges and the unit
//! double answer the same without spawning anything.
#![forbid(unsafe_code)]

use std::collections::HashMap;

/// Machine cap of devs when the user declares none.
pub const CUPO_MAQUINA_DEFECTO: usize = 12;

/// Machine cap of reviewers when the user declares none: one round of three
/// lenses, so a round never waits on itself.
pub const REVISORES_MAQUINA_DEFECTO: usize = 3;

/// Which launches a machine quota counts: devs and reviewers run in separate
/// lanes, each against its own cap, so a review round never takes a dev's
/// slot nor the other way round.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tipo {
    Dev,
    Revisor,
}

impl Tipo {
    /// Both lanes, in display order.
    pub const TODOS: [Self; 2] = [Self::Dev, Self::Revisor];

    /// Name of the lane in messages and log signatures.
    #[must_use]
    pub fn clave(self) -> &'static str {
        match self {
            Self::Dev => "devs",
            Self::Revisor => "revisores",
        }
    }

    /// Stable index for per-lane arrays.
    #[must_use]
    pub fn indice(self) -> usize {
        match self {
            Self::Dev => 0,
            Self::Revisor => 1,
        }
    }
}

/// Machine cap of one lane: `[topes] devs_maquina` for a dev and
/// `revisores_maquina` for a reviewer, of `config.toml` in the agent-relay
/// dir (`~/.agent-relay`), else the lane's default. Each user sets them, as
/// each user registers their own projects.
#[must_use]
pub fn cupo_maquina(dir_relay: Option<&std::path::Path>, tipo: Tipo) -> usize {
    let (clave, defecto) = match tipo {
        Tipo::Dev => ("devs_maquina", CUPO_MAQUINA_DEFECTO),
        Tipo::Revisor => ("revisores_maquina", REVISORES_MAQUINA_DEFECTO),
    };
    dir_relay
        .and_then(|d| std::fs::read_to_string(d.join("config.toml")).ok())
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("topes")?.get(clave)?.as_integer())
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n > 0)
        .unwrap_or(defecto)
}

/// Build-cache cap of this machine, in GB: `[topes] cache_build_max_gb` of
/// the same `config.toml` [`cupo_maquina`] reads. The ONE key the build
/// cache trim judges by. Absent, zero or unreadable means no cap declared:
/// nothing is trimmed on a guess.
#[must_use]
pub fn cache_build_max_gb(dir_relay: Option<&std::path::Path>) -> Option<f64> {
    dir_relay
        .and_then(|d| std::fs::read_to_string(d.join("config.toml")).ok())
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| {
            let v = t.get("topes")?.get("cache_build_max_gb")?;
            v.as_float().or_else(|| v.as_integer().map(|n| n as f64))
        })
        .filter(|n| *n > 0.0)
}

/// The cache cap in bytes (`cache_build_max_gb` × 10⁹, the GB this codebase
/// already uses for disk), or `None` when the machine declares no cap.
#[must_use]
pub fn cache_build_max_bytes(dir_relay: Option<&std::path::Path>) -> Option<u64> {
    cache_build_max_gb(dir_relay).map(|gb| (gb * 1_000_000_000.0) as u64)
}

/// Guaranteed share of one project: the machine cap over the registered
/// projects (owner, 2026-12-09: 12 over 3 guarantees 4 each). Free slots
/// are lent: `a` 8 + `b` 4 is legal, and a `c` with demand below its share
/// stops whoever holds more than theirs, so it gets up to 4.
#[must_use]
pub fn parte_justa(tope: usize, proyectos: usize) -> f64 {
    tope as f64 / proyectos.max(1) as f64
}

/// Whether the free slots exceed what the other projects with demand still
/// lack to reach their guaranteed share: those extra slots are lent. Owner,
/// 2026-12-09: «agent-relay no tiene 4 cupos sino 12; tiene seguro 4, los
/// otros 8 puede cederlos si otro empieza a trabajar». A project over its
/// share keeps launching while the machine has slots nobody is owed; it
/// stops (and yields as its devs finish) once the free slots are only the
/// ones another project with work waiting is guaranteed.
#[must_use]
pub fn presta_libres(tope: usize, total: usize, parte: f64, otros: &[(usize, bool)]) -> bool {
    let debido: f64 = otros
        .iter()
        .filter(|(_, demanda)| *demanda)
        .map(|(vivos, _)| (parte - *vivos as f64).max(0.0))
        .sum();
    tope.saturating_sub(total) as f64 > debido.ceil()
}

/// Free + inactive memory below this many bytes reads as low.
const MEMORIA_MIN_BYTES: u64 = 2_000_000_000;

/// Resources the launch decision checks before the quota.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Recursos {
    /// Free disk on the gestion volume, in GB.
    pub disco_libre_gb: f64,
    /// Free + inactive memory below the floor.
    pub memoria_baja: bool,
}

impl Default for Recursos {
    /// Abundant: old payloads without resources decide by quota alone.
    fn default() -> Self {
        Self {
            disco_libre_gb: f64::INFINITY,
            memoria_baja: false,
        }
    }
}

/// One best-effort probe of the gestion volume: free GB plus the low-memory
/// flag. Unreadable values read as abundant: a broken probe must never wedge
/// launches. Memory is free + inactive pages from `vm_stat` (macOS).
pub fn sondear(ruta: &std::path::Path) -> Recursos {
    let disco = relay_avisos::disco::libre_gb(ruta);
    Recursos {
        disco_libre_gb: disco,
        memoria_baja: memoria_baja(),
    }
}

/// Free + inactive pages below the floor; anything unreadable is fine.
fn memoria_baja() -> bool {
    let salida = std::process::Command::new("vm_stat").output();
    let texto = salida
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    if texto.is_empty() {
        return false;
    }
    let mut pagina = 16384u64;
    let mut libres = 0u64;
    let mut inactivas = 0u64;
    let mut vistas = 0u32;
    for linea in texto.lines() {
        let linea = linea.trim();
        if let Some(i) = linea.find("page size of ") {
            pagina = linea[i + "page size of ".len()..]
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(pagina);
        } else if let Some(n) = numero_tras(linea, "Pages free:") {
            libres = n;
            vistas += 1;
        } else if let Some(n) = numero_tras(linea, "Pages inactive:") {
            inactivas = n;
            vistas += 1;
        }
    }
    vistas == 2 && libres.saturating_add(inactivas).saturating_mul(pagina) < MEMORIA_MIN_BYTES
}

/// Trailing integer of a `vm_stat` line, if it starts with the prefix.
fn numero_tras(linea: &str, prefijo: &str) -> Option<u64> {
    linea
        .strip_prefix(prefijo)
        .and_then(|resto| resto.trim().trim_end_matches('.').parse().ok())
}

/// `(puede, motivo)`: resources first, then the machine cap plus fair share.
///
/// `conteo` maps each known project to its live handles; `demanda` tells
/// which projects wait for a slot. `yo` must be one of the counted
/// projects; an unknown `yo` counts zero live. Disk and memory refuse before
/// the quota so a full disk or an OOM never takes another launch.
pub fn puede_lanzar(
    tope: usize,
    conteo: &HashMap<String, usize>,
    yo: &str,
    demanda: &dyn Fn(&str) -> bool,
    recursos: &Recursos,
    disco_min_gb: f64,
) -> (bool, Option<String>) {
    if recursos.disco_libre_gb < disco_min_gb {
        return (
            false,
            Some(format!(
                "free disk {} GB < {} GB",
                recorta_num(recursos.disco_libre_gb),
                recorta_num(disco_min_gb)
            )),
        );
    }
    if recursos.memoria_baja {
        return (false, Some("low memory".to_string()));
    }
    reparto(tope, conteo, yo, demanda)
}

/// The fair-share rule, the only one: the launcher and the launchable
/// projection both answer through it. `conteo` maps each project (its
/// gestion) to its live devs; `demanda` tells which wait for a slot.
#[must_use]
pub fn reparto(
    tope: usize,
    conteo: &HashMap<String, usize>,
    yo: &str,
    demanda: &dyn Fn(&str) -> bool,
) -> (bool, Option<String>) {
    let total: usize = conteo.values().sum();
    if total >= tope {
        return (false, Some(format!("sin cupo de máquina ({total}/{tope})")));
    }
    // The share splits among the active projects only: live devs, demand,
    // or the caller. An idle registered project lends its slots (owner,
    // 2026-12-09: «solo cuenten los proyectos con devs vivos o trabajo
    // esperando»).
    let activos = conteo
        .iter()
        .filter(|(p, vivos)| p.as_str() == yo || **vivos > 0 || demanda(p))
        .count();
    let parte = parte_justa(tope, activos);
    let propios = conteo.get(yo).copied().unwrap_or(0);
    if (propios as f64) < parte {
        return (true, None);
    }
    let otros: Vec<(usize, bool)> = conteo
        .iter()
        .filter(|(p, _)| p.as_str() != yo)
        .map(|(p, vivos)| (*vivos, demanda(p)))
        .collect();
    if presta_libres(tope, total, parte, &otros) {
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
                    "parte justa llena ({}/{}) y {} espera",
                    recorta(propios),
                    recorta_num(parte),
                    corto(otra),
                )),
            );
        }
    }
    (true, None)
}

/// Short display name of a gestion: basename without the `-gestion` suffix.
fn corto(ruta: &str) -> String {
    let base = ruta.rsplit('/').next().unwrap_or(ruta);
    base.strip_suffix("-gestion").unwrap_or(base).to_string()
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
