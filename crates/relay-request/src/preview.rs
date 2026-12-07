//! Identity of a local preview: never kill by name or by port alone (RUST-66).
//!
//! Ports `worktree/preview_process.py`. A preview is a pid with its `ps`
//! start time and its cwd; stopping it signals only when that identity still
//! matches, and only the pid (or its own group, the `next dev` case) that
//! holds the port. Every observation goes through [`Puertos`].

use std::collections::BTreeSet;
use std::net::IpAddr;

use relay_core::entorno::Puertos;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Cap of the close: wait for the port to free up, never escalate to SIGKILL.
pub const ESPERA_CIERRE_S: f64 = 10.0;
const INTERVALO_S: f64 = 0.1;

/// What a preview is: pid, `ps` start time and resolved cwd.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identidad {
    /// Operating-system pid.
    pub pid: u32,
    /// `ps -o lstart=` text, English or Spanish locale.
    pub started: String,
    /// Resolved working directory.
    pub cwd: String,
}

/// Why a preview operation refused; the text is the Python recipe.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ErrorPreview {
    /// Pid 0 or 1, or not an integer.
    #[error("PID inválido")]
    PidInvalido,
    /// Port outside 1..=65535.
    #[error("puerto inválido")]
    PuertoInvalido,
    /// `ps`/`lsof` failed.
    #[error("no se pudo observar: {0}")]
    Observacion(String),
    /// The pid now belongs to another process.
    #[error("PID reutilizado o identidad distinta; no se envió señal")]
    Reutilizado,
    /// Someone outside the preview's group holds the port.
    #[error("el puerto tiene un listener ajeno; no se envió señal")]
    Ajeno,
    /// It did not go down within the cap.
    #[error("preview aún activo; repite el cierre cuando termine")]
    Activo,
}

fn pid_valido(pid: &Value) -> Result<u32, ErrorPreview> {
    match pid.as_u64() {
        Some(n) if n > 1 && n <= u64::from(u32::MAX) => Ok(n as u32),
        _ => Err(ErrorPreview::PidInvalido),
    }
}

fn puerto_valido(puerto: &Value) -> Result<u16, ErrorPreview> {
    match puerto.as_u64() {
        Some(n) if (1..=65_535).contains(&n) => Ok(n as u16),
        _ => Err(ErrorPreview::PuertoInvalido),
    }
}

/// `identity(pid)`: `None` when the pid is gone or its cwd cannot be seen.
pub fn identidad(p: &impl Puertos, pid: &Value) -> Result<Option<Identidad>, ErrorPreview> {
    let pid = pid_valido(pid)?;
    let Some(started) = p.inicio(pid).map_err(ErrorPreview::Observacion)? else {
        return Ok(None);
    };
    if started.trim().is_empty() {
        return Ok(None);
    }
    let cwds = p.cwds(pid).map_err(ErrorPreview::Observacion)?;
    // A cwd that cannot be observed (deleted directory) is not this preview.
    let [cwd] = cwds.as_slice() else {
        return Ok(None);
    };
    Ok(Some(Identidad {
        pid,
        started: started.trim().to_string(),
        cwd: cwd.clone(),
    }))
}

/// `listeners(port)`: pids listening on TCP `puerto`.
pub fn escuchas(p: &impl Puertos, puerto: &Value) -> Result<BTreeSet<u32>, ErrorPreview> {
    let puerto = puerto_valido(puerto)?;
    Ok(p.escuchas(puerto)
        .map_err(ErrorPreview::Observacion)?
        .into_iter()
        .collect())
}

/// `loopback_listener`: `pid` listens on `puerto` and only on loopback.
pub fn solo_loopback(p: &impl Puertos, pid: &Value, puerto: &Value) -> Result<bool, ErrorPreview> {
    let (pid, puerto) = (pid_valido(pid)?, puerto_valido(puerto)?);
    let nombres = p
        .direcciones(pid, puerto)
        .map_err(ErrorPreview::Observacion)?;
    let hosts: Vec<&str> = nombres
        .iter()
        .map(|n| {
            n.rsplit_once(':')
                .map_or("", |(h, _)| h)
                .trim_matches(|c| c == '[' || c == ']')
        })
        .collect();
    Ok(!hosts.is_empty()
        && hosts
            .iter()
            .all(|h| h.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())))
}

const DIAS: [&str; 7] = [
    "mon lun",
    "tue mar",
    "wed mié mie",
    "thu jue",
    "fri vie",
    "sat sáb sab",
    "sun dom",
];
const MESES: [&str; 12] = [
    "jan ene", "feb", "mar", "apr abr", "may", "jun", "jul", "aug ago", "sep sept", "oct", "nov",
    "dec dic",
];

/// Monday = 0, for a valid civil date (Sakamoto).
fn dia_semana(anyo: i32, mes: u32, dia: u32) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if mes < 3 { anyo - 1 } else { anyo };
    let domingo0 = (y + y / 4 - y / 100 + y / 400 + T[mes as usize - 1] + dia as i32).rem_euclid(7);
    ((domingo0 + 6) % 7) as usize
}

fn dias_del_mes(anyo: i32, mes: u32) -> u32 {
    match mes {
        2 if (anyo % 4 == 0 && anyo % 100 != 0) || anyo % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `_started`: English or Spanish `lstart` as a civil date, no time zone.
/// The weekday must match the date; numeric-only dates are ambiguous and
/// never parse.
pub fn iniciado(texto: &str) -> Option<(i32, u32, u32, u32, u32, u32)> {
    let partes: Vec<&str> = texto.split_whitespace().collect();
    let [semana, primero, segundo, hora, anyo] = partes.as_slice() else {
        return None;
    };
    let limpio = |s: &str| s.trim_end_matches('.').to_lowercase();
    // `ps` in C prints month/day; in Spanish, day/month.
    let (mes, dia) = if primero.chars().all(|c| c.is_ascii_digit()) {
        (limpio(segundo), primero.to_string())
    } else {
        (limpio(primero), segundo.to_string())
    };
    if mes.chars().all(|c| c.is_ascii_digit()) || !dia.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mes = MESES
        .iter()
        .position(|nombres| nombres.split(' ').any(|n| n == mes))? as u32
        + 1;
    let dia: u32 = dia.parse().ok()?;
    let anyo: i32 = (anyo.len() == 4).then(|| anyo.parse().ok())??;
    let hms: Vec<u32> = hora
        .split(':')
        .map(|x| (x.len() == 2).then(|| x.parse().ok()).flatten())
        .collect::<Option<_>>()?;
    let [h, m, s] = hms.as_slice() else {
        return None;
    };
    if dia == 0 || dia > dias_del_mes(anyo, mes) || *h > 23 || *m > 59 || *s > 59 {
        return None;
    }
    let semana = limpio(semana);
    DIAS[dia_semana(anyo, mes, dia)]
        .split(' ')
        .any(|n| n == semana)
        .then_some((anyo, mes, dia, *h, *m, *s))
}

/// `same_identity`: pid, cwd and a recognised start date; unknowns never match.
pub fn misma(observado: Option<&Identidad>, esperado: &Value) -> bool {
    let Some(o) = observado else {
        return false;
    };
    let fecha = iniciado(&o.started);
    o.pid > 1
        && !o.cwd.is_empty()
        && esperado.get("pid").and_then(Value::as_u64) == Some(u64::from(o.pid))
        && esperado.get("cwd").and_then(Value::as_str) == Some(o.cwd.as_str())
        && fecha.is_some()
        && fecha
            == esperado
                .get("started")
                .and_then(Value::as_str)
                .and_then(iniciado)
}

/// `alive(preview)`: the registered identity is still the live process.
pub fn viva(p: &impl Puertos, previo: &Value) -> Result<bool, ErrorPreview> {
    let pid = previo.get("pid").cloned().unwrap_or(Value::Null);
    Ok(misma(identidad(p, &pid)?.as_ref(), previo))
}

fn sigue(
    p: &impl Puertos,
    previo: &Value,
    pid: &Value,
    puerto: &Value,
) -> Result<bool, ErrorPreview> {
    Ok(misma(identidad(p, pid)?.as_ref(), previo) || !escuchas(p, puerto)?.is_empty())
}

/// `stop(preview)`: SIGTERM only to the registered identity, to its whole
/// group when a child of it holds the port (`next dev`). Waits up to
/// [`ESPERA_CIERRE_S`] for a group; never escalates to SIGKILL.
pub fn detener(p: &mut impl Puertos, previo: &Value) -> Result<(), ErrorPreview> {
    let pid_v = previo.get("pid").cloned().unwrap_or(Value::Null);
    let puerto_v = previo.get("port").cloned().unwrap_or(Value::Null);
    // The registered pid died: the port may belong to another project now.
    let Some(observado) = identidad(p, &pid_v)? else {
        return Ok(());
    };
    if !misma(Some(&observado), previo) {
        return Err(ErrorPreview::Reutilizado);
    }
    let pid = observado.pid;
    let duenos = escuchas(p, &puerto_v)?;
    let grupo = p.grupo(pid);
    let hijos: BTreeSet<u32> = duenos.iter().copied().filter(|d| *d != pid).collect();
    if hijos
        .iter()
        .any(|h| grupo.is_none() || p.grupo(*h) != grupo)
    {
        return Err(ErrorPreview::Ajeno);
    }
    let grupo_senalado = if hijos.is_empty() {
        p.terminar(pid, false).map_err(ErrorPreview::Observacion)?;
        false
    } else {
        p.terminar(pid, true).map_err(ErrorPreview::Observacion)?
    };
    if !grupo_senalado {
        return if sigue(p, previo, &pid_v, &puerto_v)? {
            Err(ErrorPreview::Activo)
        } else {
            Ok(())
        };
    }
    let mut esperado = 0.0;
    while sigue(p, previo, &pid_v, &puerto_v)? {
        if esperado >= ESPERA_CIERRE_S {
            return Err(ErrorPreview::Activo);
        }
        p.esperar(INTERVALO_S);
        esperado += INTERVALO_S;
    }
    Ok(())
}
