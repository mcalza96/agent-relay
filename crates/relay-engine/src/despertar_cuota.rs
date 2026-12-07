//! Quota, blockage alarms and process candidates for the wake nucleus.
//!
//! Ports the CUOTA-AGOTADA policy, the PO blockage notice and the
//! PROCESOS-HUERFANOS candidate rule from `wakeup/wake_loop.py`. Decisions
//! are pure over caller-supplied evidence; the caller keeps the locks, the
//! file writes and the signals.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Value};

/// Quota mark file prefix (`<buzon>/.cuota-<harness>`).
pub const CUOTA_PREFIJO: &str = ".cuota-";

/// The mark path for a harness; `None` on a bad harness name.
#[must_use]
pub fn ruta_cuota(root: &Path, harness: &str) -> Option<std::path::PathBuf> {
    if harness.is_empty()
        || !harness
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return None;
    }
    Some(root.join(format!("{CUOTA_PREFIJO}{harness}")))
}

/// Live resume time of the mark, or `None` when missing, past or shapeless.
#[must_use]
pub fn cuota_hasta(marca: Option<&Value>, ahora: f64) -> Option<f64> {
    let hasta = marca?.get("hasta")?.as_str()?;
    let ts = parsear_iso(hasta)?;
    (ts > ahora).then_some(ts)
}

/// Parses `YYYY-MM-DDTHH:MM:SS[.f][±HH:MM|Z]` to epoch seconds.
#[must_use]
pub fn parsear_iso(texto: &str) -> Option<f64> {
    let (fecha_hora, zona) = if let Some(base) = texto.strip_suffix('Z') {
        (base, "+00:00")
    } else if let Some(i) = texto.rfind(['+', '-']) {
        if i < 10 {
            return None;
        }
        (&texto[..i], &texto[i..])
    } else {
        (texto, "+00:00")
    };
    let (fecha, hora) = fecha_hora.split_once('T')?;
    let mut f = fecha.split('-');
    let (anyo, mes, dia): (i64, i64, i64) = (
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
    );
    if f.next().is_some() || !(1..=12).contains(&mes) || !(1..=31).contains(&dia) {
        return None;
    }
    let mut h = hora.split(':');
    let hh: i64 = h.next()?.parse().ok()?;
    let mm: i64 = h.next()?.parse().ok()?;
    let ss: f64 = h.next()?.parse().ok()?;
    if h.next().is_some() || hh > 23 || mm > 59 || ss >= 61.0 {
        return None;
    }
    let zona = zona.strip_suffix(":00").unwrap_or(zona);
    let (zh, zm): (i64, i64) = if zona == "+00" || zona == "+00:00" {
        (0, 0)
    } else {
        let z = zona.strip_prefix(['+', '-'])?;
        let mut z = z.split(':');
        (z.next()?.parse().ok()?, z.next()?.parse().ok()?)
    };
    let signo = if zona.starts_with('-') { -1.0 } else { 1.0 };
    let (y, m) = if mes <= 2 {
        (anyo - 1, mes + 12)
    } else {
        (anyo, mes)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m - 3) + 2) / 5 + dia - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let dias = era * 146_097 + doe - 719_468;
    Some(
        dias as f64 * 86_400.0 + (hh * 3_600 + mm * 60) as f64 + ss
            - signo * (zh * 3_600 + zm * 60) as f64,
    )
}

/// Resume time truncated to seconds with its offset, like the quota
/// notice text (`isoformat(timespec="seconds")`); shapeless input passes
/// through unchanged.
#[must_use]
pub fn iso_segundos(reanudar: &str) -> String {
    let t = match reanudar.find('T') {
        Some(i) => i,
        None => return reanudar.to_string(),
    };
    let (fecha, resto) = reanudar.split_at(t);
    let cuerpo = &resto[1..];
    let zona = match cuerpo.rfind(['+', '-']) {
        Some(i) if i >= 8 => Some(i),
        _ => cuerpo.rfind('Z'),
    };
    let Some(z) = zona else {
        return reanudar.to_string();
    };
    let (hora, zona) = cuerpo.split_at(z);
    let hora = hora.split('.').next().unwrap_or(hora);
    format!("{fecha}T{hora}{zona}")
}

/// Decision for `atender_cuota`: create the mark once per episode, or skip.
///
/// `marca` is the current mark file content (`None` when missing); `reanudar`
/// is the resume time in ISO form, echoed verbatim into the mark and
/// truncated to seconds in the text (like the original quota notice).
#[must_use]
pub fn cuota_atender(
    marca: Option<&Value>,
    harness: &str,
    reanudar: &str,
    sesiones: &[String],
) -> Value {
    // An explicit JSON null is "no mark" (the bridge sends the file content
    // or null when missing); only an object counts as an existing mark.
    if marca.is_some_and(|m| !m.is_null()) {
        return json!({"creada": false});
    }
    let vistos: Vec<&str> = sesiones
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let ids = if vistos.is_empty() {
        "(ninguno)".to_string()
    } else {
        vistos.join(", ")
    };
    json!({
        "creada": true,
        "marca": {"harness": harness, "hasta": reanudar, "sesiones": sesiones},
        "texto": format!(
            "[aviso] cuota de {harness} agotada; se reanuda {}; {} devs murieron sin entregar: {ids}",
            iso_segundos(reanudar),
            sesiones.len(),
        ),
    })
}

/// Which stored ids come back on resume (never recomputed: exactly the mark).
#[must_use]
pub fn cuota_reencolados(marca: &Value, registros: &[Value]) -> Vec<String> {
    let sesiones: Vec<String> = marca
        .get("sesiones")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if sesiones.is_empty() {
        return Vec::new();
    }
    let por_sesion: HashMap<&str, &Value> = registros
        .iter()
        .filter_map(|e| Some((e.get("session")?.as_str()?, e)))
        .collect();
    let mut vistos = HashSet::new();
    let mut fuera = Vec::new();
    for sid in &sesiones {
        if !vistos.insert(sid) {
            continue;
        }
        if let Some(entry) = por_sesion.get(sid.as_str()) {
            if let Some(id) = entry.get("id").and_then(Value::as_str) {
                fuera.push(id.to_string());
            }
        }
    }
    fuera
}

/// One blockage notice: which unread non-wake message keys are new.
#[must_use]
pub fn bloqueo_nuevos(mensajes: &[Value], enviados: &HashSet<String>, buzon: &str) -> Vec<Value> {
    mensajes
        .iter()
        .filter(|m| {
            m.get("sender").and_then(Value::as_str) != Some("wake")
                && m.get("unread").and_then(Value::as_bool) == Some(true)
        })
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?;
            let clave = format!("{buzon} {id}");
            (!enviados.contains(&clave)).then(|| {
                json!({"clave": clave, "id": id,
                       "enviado": m.get("sent").cloned().unwrap_or(Value::Null)})
            })
        })
        .collect()
}

/// Candidate pids with their cwd inside `top`, plus script matches.
///
/// `vistos` maps pid to its resolved cwd; `scripts` maps pid to the resolved
/// absolute script paths of its command (first token and first non-option
/// token, like `procesos.script_en`; the caller resolves them). The caller
/// keeps the signals and the waits; only the selection moves here.
#[must_use]
pub fn procesos_candidatos(
    vistos: &HashMap<i64, String>,
    scripts: &HashMap<i64, Vec<String>>,
    top: &str,
) -> Vec<i64> {
    let mut fuera: HashSet<i64> = HashSet::new();
    for (pid, cwd) in vistos {
        if dentro(cwd, top) {
            fuera.insert(*pid);
        }
    }
    for (pid, rutas) in scripts {
        if rutas.iter().any(|parte| dentro(parte, top)) {
            fuera.insert(*pid);
        }
    }
    let mut lista: Vec<i64> = fuera.into_iter().collect();
    lista.sort_unstable();
    lista
}

fn dentro(ruta: &str, top: &str) -> bool {
    ruta == top || ruta.starts_with(&format!("{top}/"))
}
