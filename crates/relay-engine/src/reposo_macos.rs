//! macOS sleep source (RUST-50): `pmset -g log` behind [`FuenteReposo`].
//!
//! Ports `scripts/messaging/reposo_macos.py`. The log format and the
//! `sysctl` fast path live here; the core (`relay_core::reloj`) only sees
//! `(start, end)` epoch pairs and never knows about macOS.

use relay_core::reloj::{recortar, FuenteReposo};

/// Cache file name inside `<gestion>/.sesiones/`.
pub const NOMBRE_CACHE: &str = "reposo.json";

/// Last 48 h are kept, like the Python cache.
pub const VENTANA_CACHE_S: f64 = 48.0 * 3600.0;

/// Sleep pairs of the pass, memoized by the caller.
#[derive(Debug, Default)]
pub struct FuenteMac {
    memo: Option<Vec<(f64, f64)>>,
}

impl FuenteMac {
    /// Fresh pass: the next read goes to the system.
    #[must_use]
    pub fn nueva() -> Self {
        Self::default()
    }
}

impl FuenteReposo for FuenteMac {
    fn intervalos(&self, _desde: f64, _hasta: f64) -> Vec<(f64, f64)> {
        // The memo holds the whole pass; `reloj` clips each window.
        self.memo.clone().unwrap_or_default()
    }
}

/// Days since civil 1970-01-01 (Howard Hinnant's algorithm, no clock crate).
fn dias_desde_civil(anyo: i64, mes: i64, dia: i64) -> i64 {
    let y = if mes <= 2 { anyo - 1 } else { anyo };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mes + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dia - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `YYYY-MM-DD HH:MM:SS ±ZZZZ` to epoch seconds; `None` on bad shape.
fn epoch(fecha: &str, hora: &str, zona: &str) -> Option<f64> {
    let (a, m, d) = (
        fecha.get(..4)?.parse().ok()?,
        fecha.get(5..7)?.parse().ok()?,
        fecha.get(8..)?.parse().ok()?,
    );
    let (h, mi, s): (i64, i64, i64) = (
        hora.get(..2)?.parse().ok()?,
        hora.get(3..5)?.parse().ok()?,
        hora.get(6..)?.parse().ok()?,
    );
    let signo: i64 = match zona.get(..1)? {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let zh: i64 = zona.get(1..3)?.parse().ok()?;
    let zm: i64 = zona.get(3..)?.parse().ok()?;
    let (a, m, d): (i64, i64, i64) = (a, m, d);
    Some(
        (dias_desde_civil(a, m, d) * 86400 + h * 3600 + mi * 60 + s - signo * (zh * 3600 + zm * 60))
            as f64,
    )
}

/// Trailing `N secs` of a Sleep line; `None` without it.
fn duracion(resto: &str) -> Option<f64> {
    let mut previo: Option<&str> = None;
    for token in resto.split_whitespace() {
        if token.trim_matches(|c: char| !c.is_alphanumeric()) == "secs" {
            let crudo = previo?.trim_matches(|c: char| !c.is_ascii_digit());
            if !crudo.is_empty() && crudo.chars().all(|c| c.is_ascii_digit()) {
                return crudo.parse::<f64>().ok();
            }
            return None;
        }
        previo = Some(token);
    }
    None
}

/// Epoch pairs of a fixed `pmset -g log` text.
///
/// A `Sleep … N secs` line already carries its length; without it, the
/// segment closes on the next `Wake`/`DarkWake`. Short `DarkWake`s only cut
/// the open segment, exactly like Python.
#[must_use]
pub fn parse_log(texto: &str) -> Vec<(f64, f64)> {
    let mut pares = Vec::new();
    let mut abierto: Option<f64> = None;
    for linea in texto.split('\n') {
        let mut partes = linea.splitn(4, ' ');
        let (Some(fecha), Some(hora), Some(zona), Some(cola)) =
            (partes.next(), partes.next(), partes.next(), partes.next())
        else {
            continue;
        };
        if fecha.len() != 10 || hora.len() != 8 || zona.len() != 5 {
            continue;
        }
        let mut evento = cola.splitn(2, ' ');
        let (Some(nombre), Some(resto)) = (evento.next(), evento.next()) else {
            continue;
        };
        if !matches!(nombre, "Sleep" | "Wake" | "DarkWake") {
            continue;
        }
        // `2026-1-1` style dates never match the fixed slices above.
        if fecha.as_bytes().get(4) != Some(&b'-') {
            continue;
        }
        let Some(momento) = epoch(fecha, hora, zona) else {
            continue;
        };
        if nombre == "Sleep" {
            if let Some(secs) = duracion(resto) {
                if let Some(inicio) = abierto {
                    if momento > inicio {
                        pares.push((inicio, momento));
                    }
                }
                let fin = momento + secs;
                if fin > momento {
                    pares.push((momento, fin));
                }
                abierto = None;
            } else if abierto.is_none() {
                abierto = Some(momento);
            }
        } else if let Some(inicio) = abierto.take() {
            if momento > inicio {
                pares.push((inicio, momento));
            }
        }
    }
    pares
}

/// Seconds of the last wake from `sysctl -n kern.waketime`; `None` unreadable.
#[must_use]
pub fn waketime_de(salida: &str) -> Option<String> {
    let (_, cola) = salida.split_once("sec")?;
    let (_, cola) = cola.split_once('=')?;
    let numero: String = cola
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if numero.is_empty() {
        None
    } else {
        Some(numero)
    }
}

/// Saved pass, or `None` on missing, corrupt or shapeless file.
#[must_use]
pub fn leer_cache(camino: &std::path::Path) -> Option<(String, Vec<(f64, f64)>)> {
    let texto = std::fs::read_to_string(camino).ok()?;
    let valor: serde_json::Value = serde_json::from_str(&texto).ok()?;
    let mapa = valor.as_object()?;
    let waketime = mapa.get("waketime")?.as_str()?.to_string();
    let pares = mapa
        .get("intervalos")?
        .as_array()?
        .iter()
        .filter_map(|par| {
            let a = par.as_array()?;
            Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
        })
        .collect();
    Some((waketime, pares))
}

/// Atomic best-effort write; a failure never breaks the measurement.
pub fn guardar_cache(camino: &std::path::Path, waketime: &str, pares: &[(f64, f64)]) {
    if let Some(padre) = camino.parent() {
        if std::fs::create_dir_all(padre).is_err() {
            return;
        }
    }
    let tmp = camino.with_extension("tmp");
    let texto = serde_json::json!({"waketime": waketime, "intervalos": pares}).to_string();
    if std::fs::write(&tmp, texto).is_ok() {
        let _ = std::fs::rename(&tmp, camino);
    }
}

/// Pass intervals with the `sysctl` fast path: same waketime reuses the
/// cache; a wake (or no `sysctl`/cache) parses fresh `pmset` output and
/// refreshes the last 48 h.
pub fn seleccionar(
    actual: Option<&str>,
    guardado: Option<(String, Vec<(f64, f64)>)>,
    pares_pmset: Vec<(f64, f64)>,
    ahora: f64,
) -> (Vec<(f64, f64)>, bool) {
    if let (Some(actual), Some((wake, pares))) = (actual, &guardado) {
        if wake == actual {
            return (pares.clone(), false);
        }
    }
    let recientes = recortar(&pares_pmset, ahora - VENTANA_CACHE_S, ahora);
    (recientes, true)
}
