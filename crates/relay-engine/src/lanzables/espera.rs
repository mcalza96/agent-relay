//! Resolved `espera:` conditions and the `cerrados:`/`merge:`/clock parsers.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// One `espera:` condition, already resolved by whoever feeds the projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Espera {
    /// Condition text without the `espera:` prefix (`merge:#12`, `hora:09:00`, …).
    pub cond: String,
    /// Resolution: fulfilled, pending, or invalid (fail-closed, like Python).
    pub estado: EstadoEspera,
}

/// Resolution of an `espera:` condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoEspera {
    Cumplida,
    Pendiente,
    Invalida,
}

/// Splits resolved conditions into (pending details, fulfilled texts).
pub fn espera(conds: &[Espera]) -> (Vec<String>, Vec<String>) {
    let mut pendientes = Vec::new();
    let mut cumplidas = Vec::new();
    for e in conds {
        match e.estado {
            EstadoEspera::Cumplida => cumplidas.push(e.cond.clone()),
            EstadoEspera::Pendiente => pendientes.push(format!("espera: {}", e.cond)),
            EstadoEspera::Invalida => {
                pendientes.push(format!("espera: condición inválida {}", e.cond));
            }
        }
    }
    (pendientes, cumplidas)
}

/// Splits the `Depends on` cell into (raw `espera:` values, raw aviso value).
fn campos_hitos(depende: &str) -> (Vec<String>, Option<String>) {
    let mut esperas = Vec::new();
    let mut aviso: Option<String> = None;
    for (nombre, largo) in [("espera", 6), ("al-cumplirse", 12)] {
        let mut k = 0;
        while k + largo <= depende.len() {
            if depende
                .get(k..)
                .and_then(|r| r.get(..largo))
                .is_some_and(|s| s.eq_ignore_ascii_case(nombre))
                && ancla_campo(depende, k)
            {
                let bytes = depende.as_bytes();
                let mut j = k + largo;
                while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                    j += 1;
                }
                if bytes.get(j) == Some(&b':') {
                    j += 1;
                    let fin = depende[j..].find(';').map_or(depende.len(), |p| j + p);
                    let valor = depende[j..fin].to_string();
                    if nombre == "espera" {
                        esperas.push(valor);
                    } else if aviso.is_none() {
                        aviso = Some(valor);
                    }
                    k = fin;
                    continue;
                }
            }
            k += 1;
        }
    }
    (esperas, aviso)
}

/// Field anchor: start of cell or only whitespace after the previous `;`.
fn ancla_campo(texto: &str, ini: usize) -> bool {
    let bytes = texto.as_bytes();
    let mut j = ini;
    while j > 0 && (bytes[j - 1] == b' ' || bytes[j - 1] == b'\t') {
        j -= 1;
    }
    j == 0 || bytes[j - 1] == b';'
}

/// Resolves raw `espera:` conditions against the shared context.
///
/// `conocidos` are the tickets the `cerrados:` pattern can match (board plus
/// archived), `merges` the merged PR numbers, `decisiones` the taken decision
/// ids, `verdes` the lines with green evidence, `ahora_min` the local minutes
/// since midnight (if the feeder knows the clock).
pub fn resolver_espera(
    depende: &str,
    cerrados: &BTreeSet<String>,
    conocidos: &BTreeSet<String>,
    merges: &BTreeSet<u64>,
    decisiones: &BTreeSet<String>,
    verdes: &BTreeSet<String>,
    ahora_min: Option<u32>,
) -> (Vec<Espera>, Option<String>) {
    let (campos, aviso_raw) = campos_hitos(depende);
    let mut espera = Vec::new();
    for campo in campos {
        for cond in campo.split(',') {
            let cond = cond.trim();
            if cond.is_empty() {
                continue;
            }
            espera.push(Espera {
                estado: estado_cond(
                    cond, cerrados, conocidos, merges, decisiones, verdes, ahora_min,
                ),
                cond: cond.to_string(),
            });
        }
    }
    (espera, aviso_de(aviso_raw.as_deref()))
}

/// The `al-cumplirse:avisar:PM-x` target, if the raw value is well formed.
fn aviso_de(valor: Option<&str>) -> Option<String> {
    let valor = valor?.trim();
    if valor.len() > 7 && valor[..7].eq_ignore_ascii_case("avisar:") {
        let nombre: String = valor[7..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if !nombre.is_empty() {
            return Some(format!("{}{nombre}", &valor[..7]));
        }
    }
    None
}

fn estado_cond(
    cond: &str,
    cerrados: &BTreeSet<String>,
    conocidos: &BTreeSet<String>,
    merges: &BTreeSet<u64>,
    decisiones: &BTreeSet<String>,
    verdes: &BTreeSet<String>,
    ahora_min: Option<u32>,
) -> EstadoEspera {
    let (kind, valor) = cond.split_once(':').unwrap_or(("", ""));
    if kind.eq_ignore_ascii_case("merge") && valor.starts_with('#') {
        let num = &valor[1..];
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            return match num.parse::<u64>() {
                Ok(n) if merges.contains(&n) => EstadoEspera::Cumplida,
                Ok(_) => EstadoEspera::Pendiente,
                Err(_) => EstadoEspera::Invalida,
            };
        }
        return EstadoEspera::Invalida;
    }
    if kind.eq_ignore_ascii_case("decision") {
        if valido_nombre(valor) {
            return if decisiones.contains(valor) {
                EstadoEspera::Cumplida
            } else {
                EstadoEspera::Pendiente
            };
        }
        return EstadoEspera::Invalida;
    }
    if kind.eq_ignore_ascii_case("linea-verde") {
        if valido_nombre(valor) {
            return if verdes.contains(valor) {
                EstadoEspera::Cumplida
            } else {
                EstadoEspera::Pendiente
            };
        }
        return EstadoEspera::Invalida;
    }
    if kind.eq_ignore_ascii_case("hora") {
        return match (hhmn(valor), ahora_min) {
            (Some(min), Some(ahora)) if ahora >= min => EstadoEspera::Cumplida,
            (Some(_), _) => EstadoEspera::Pendiente,
            (None, _) => EstadoEspera::Invalida,
        };
    }
    if kind.eq_ignore_ascii_case("cerrados") {
        if valor.is_empty()
            || !valor
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_*?[]-".contains(&b))
        {
            return EstadoEspera::Invalida;
        }
        let afectados: BTreeSet<&String> =
            conocidos.iter().filter(|t| glob_match(valor, t)).collect();
        return if !afectados.is_empty() && afectados.iter().all(|t| cerrados.contains(*t)) {
            EstadoEspera::Cumplida
        } else {
            EstadoEspera::Pendiente
        };
    }
    EstadoEspera::Invalida
}

/// `decision:`/`linea-verde:` values: ASCII alnum first, `[A-Za-z0-9_-]*` rest.
fn valido_nombre(v: &str) -> bool {
    let bytes = v.as_bytes();
    if bytes.is_empty() || !(bytes[0] as char).is_ascii_alphanumeric() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| (*b as char).is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

fn hhmn(v: &str) -> Option<u32> {
    let (h, m) = v.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    if h > 23 || m > 59 {
        return None;
    }
    Some(h * 60 + m)
}

/// `fnmatch.fnmatchcase` for ticket patterns (`*`, `?`, `[...]`).
pub fn glob_match(patron: &str, texto: &str) -> bool {
    fn clase(p: &[u8], mut i: usize, c: u8) -> Option<usize> {
        i += 1;
        let mut negado = false;
        if p.get(i) == Some(&b'!') {
            negado = true;
            i += 1;
        }
        let mut coincide = false;
        let mut primero = true;
        while let Some(&b) = p.get(i) {
            if b == b']' && !primero {
                i += 1;
                break;
            }
            primero = false;
            if p.get(i + 1) == Some(&b'-') && p.get(i + 2).is_some_and(|&x| x != b']') {
                let (lo, hi) = (p[i], p[i + 2]);
                if lo <= c && c <= hi {
                    coincide = true;
                }
                i += 3;
            } else {
                if p[i] == c {
                    coincide = true;
                }
                i += 1;
            }
        }
        if coincide != negado {
            Some(i)
        } else {
            None
        }
    }
    fn rec(p: &[u8], t: &[u8]) -> bool {
        if p.is_empty() {
            return t.is_empty();
        }
        match p[0] {
            b'*' => {
                let mut k = 1;
                while k < p.len() && p[k] == b'*' {
                    k += 1;
                }
                (0..=t.len()).any(|i| rec(&p[k..], &t[i..]))
            }
            b'?' => !t.is_empty() && rec(&p[1..], &t[1..]),
            b'[' => {
                if t.is_empty() {
                    return false;
                }
                match clase(p, 0, t[0]) {
                    Some(j) => rec(&p[j..], &t[1..]),
                    None => false,
                }
            }
            b => !t.is_empty() && t[0] == b && rec(&p[1..], &t[1..]),
        }
    }
    rec(patron.as_bytes(), texto.as_bytes())
}

/// Local minutes since midnight from an RFC 3339 UTC instant (`Reloj::ahora`).
///
/// `Sistema::ahora` always emits `Z`, so this is UTC wall time; the native
/// CLI documents the gap for `hora:` conditions on non-UTC machines.
pub fn minutos_de_instante(instante: &str) -> Option<u32> {
    let t = instante.split('T').nth(1)?;
    let fin = t.find(['+', '-', 'Z']).unwrap_or(t.len());
    let (h, m) = t[..fin].split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    if h > 23 || m > 59 {
        return None;
    }
    Some(h * 60 + m)
}
