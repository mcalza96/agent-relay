//! The `.wakes.log` file the wake nucleus owns: stamp codec, tail scan and
//! decision-line queries. Everything here is pure over caller-supplied bytes
//! except `registrar` and the two `leer_*` readers, which only touch the
//! log this module owns.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use fs4::FileExt;

/// Tail window for the last-wake scan: the log grows unbounded, the decision
/// cost stays constant.
pub const COLA_BYTES: usize = 256 * 1024;

/// `<root>/.wakes.log`.
#[must_use]
pub fn ruta_log(root: &Path) -> PathBuf {
    root.join(".wakes.log")
}

/// Append one decision line, under an exclusive lock.
pub fn registrar(
    root: &Path,
    pm: &str,
    que: &str,
    ahora: f64,
    desplazamiento_s: i64,
) -> std::io::Result<()> {
    let archivo = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ruta_log(root))?;
    archivo.lock()?;
    use std::io::Write;
    let mut archivo = archivo;
    let salida = writeln!(archivo, "{} {pm} {que}", estampa(ahora, desplazamiento_s));
    FileExt::unlock(&archivo)?;
    salida
}

/// `2026-12-06 14:11 -0300` from epoch seconds and a zone offset in seconds.
#[must_use]
pub fn estampa(ahora: f64, desplazamiento_s: i64) -> String {
    let (fecha, hora, minuto) = civil(ahora + desplazamiento_s as f64);
    let signo = if desplazamiento_s < 0 { '-' } else { '+' };
    let resto = desplazamiento_s.abs();
    let (zh, zm) = (resto / 3_600, resto % 3_600 / 60);
    format!("{fecha} {hora:02}:{minuto:02} {signo}{zh:02}{zm:02}")
}

/// `(date, hour, minute)` for epoch seconds (Hinnant's civil date, UTC).
fn civil(ahora: f64) -> (String, u32, u32) {
    let dias = (ahora.div_euclid(86_400.0)) as i64 + 719_468;
    let era = dias.div_euclid(146_097);
    let dia_era = dias.rem_euclid(146_097);
    let anyo_era = (dia_era - dia_era / 1_460 + dia_era / 36_524 - dia_era / 146_096) / 365;
    let dia_anyo = dia_era - (365 * anyo_era + anyo_era / 4 - anyo_era / 100);
    let mes_p = (5 * dia_anyo + 2) / 153;
    let dia = (dia_anyo - (153 * mes_p + 2) / 5 + 1) as u32;
    let mes = (if mes_p < 10 { mes_p + 3 } else { mes_p - 9 }) as u32;
    let anyo = (era * 400 + anyo_era + i64::from(mes <= 2)) as u32;
    let resto = ahora.rem_euclid(86_400.0) as u32;
    (
        format!("{anyo:04}-{mes:02}-{dia:02}"),
        resto / 3_600,
        resto % 3_600 / 60,
    )
}

/// Epoch seconds for `YYYY-MM-DD HH:MM ±HHMM`; `None` on bad shape.
#[must_use]
pub fn parsear_estampa(texto: &str) -> Option<f64> {
    let (fecha_hora, zona) = texto.rsplit_once(' ')?;
    let (fecha, hora) = fecha_hora.split_once(' ')?;
    let mut f = fecha.split('-');
    let (anyo, mes, dia): (i64, i64, i64) = (
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
    );
    if f.next().is_some() {
        return None;
    }
    let mut h = hora.split(':');
    let (hh, mm): (i64, i64) = (h.next()?.parse().ok()?, h.next()?.parse().ok()?);
    if h.next().is_some()
        || hh > 23
        || mm > 59
        || !(1..=12).contains(&mes)
        || !(1..=31).contains(&dia)
    {
        return None;
    }
    let resto = zona.strip_prefix(['+', '-'])?;
    if zona.len() != 5 || resto.len() != 4 {
        return None;
    }
    let (zh, zm): (i64, i64) = (resto[..2].parse().ok()?, resto[2..].parse().ok()?);
    let signo = if zona.starts_with('-') { -1 } else { 1 };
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
        dias as f64 * 86_400.0 + (hh * 3_600 + mm * 60) as f64
            - signo as f64 * (zh * 3_600 + zm * 60) as f64,
    )
}

/// Whitespace fields of one log line.
fn campos(linea: &str) -> Vec<&str> {
    linea.split_whitespace().collect()
}

/// The line belongs to this mailbox (`<fecha> <hora> <zona> <pm> ...`).
fn del_buzon(partes: &[&str], pm: &str) -> bool {
    partes.len() > 6 && partes[3] == pm
}

/// Ids a previous wake already announced to `sid` (never twice per message).
#[must_use]
pub fn ids_anunciados(contenido: &str, pm: &str, sid: &str) -> HashSet<String> {
    let mut ids = HashSet::new();
    for linea in contenido.lines() {
        let partes = campos(linea);
        if del_buzon(&partes, pm) && partes[4] == "woke" && partes[5] == sid {
            ids.extend(partes[7..].iter().map(|s| (*s).to_string()));
        }
    }
    ids
}

/// Whether the `skipped: <sid> no despertable` mark is already logged.
#[must_use]
pub fn no_despertable_anunciado(contenido: &str, pm: &str, sid: &str) -> bool {
    contenido.lines().any(|linea| {
        let partes = campos(linea);
        del_buzon(&partes, pm) && partes[4] == "skipped:" && partes[5] == sid && partes[6] == "no"
    })
}

/// Epoch of the last `woke` of this mailbox, scanning only the tail.
#[must_use]
pub fn ultimo_despertar(cola: &[u8], pm: &str) -> Option<f64> {
    let texto = String::from_utf8_lossy(cola);
    for linea in texto.lines().rev() {
        let partes = campos(linea);
        if del_buzon(&partes, pm) && partes[4] == "woke" {
            if let Some(ts) = parsear_estampa(&partes[..3].join(" ")) {
                return Some(ts);
            }
        }
    }
    None
}

/// Last bytes of the log (a possibly split first line drops whole).
#[must_use]
pub fn cola_log(contenido: &[u8]) -> &[u8] {
    if contenido.len() <= COLA_BYTES {
        return contenido;
    }
    let corte = contenido.len() - COLA_BYTES;
    let inicio = contenido[corte..]
        .iter()
        .position(|b| *b == b'\n')
        .map_or(contenido.len(), |p| corte + p + 1);
    &contenido[inicio.min(contenido.len())..]
}

/// Raw log bytes (`[]` when the mailbox never woke).
pub(crate) fn leer_bytes_log(root: &Path) -> Vec<u8> {
    std::fs::read(ruta_log(root)).unwrap_or_default()
}

/// Whole log text (`""` when the mailbox never woke).
pub(crate) fn leer_log(root: &Path) -> String {
    String::from_utf8_lossy(&leer_bytes_log(root)).into_owned()
}
