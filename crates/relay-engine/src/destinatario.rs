//! Validación del destinatario de `send`.
//!
//! Roles and sessions make the writable mailboxes; anything else never writes.
//! The ranking names the closest neighbours in refusals. Only caller:
//! the native `relay inbox send`.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

/// `.pm-sessions.json` of the inbox; missing reads as no sessions.
/// Only corrupt JSON fails closed.
pub fn registro(root: &Path) -> Result<HashMap<String, String>, String> {
    let texto = match std::fs::read_to_string(root.join(".pm-sessions.json")) {
        Ok(texto) => texto,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => return Err(format!("no se puede leer el registro de sesiones: {e}")),
    };
    let datos: Value = serde_json::from_str(&texto)
        .map_err(|e| format!("no se puede leer el registro de sesiones: {e}"))?;
    let mapa = datos
        .as_object()
        .ok_or_else(|| "el registro de sesiones no es un objeto".to_string())?;
    let mut salida = HashMap::new();
    for (buzon, entrada) in mapa {
        if let Some(sesion) = sesion_de(entrada) {
            salida.insert(buzon.clone(), sesion);
        }
    }
    Ok(salida)
}

/// Session id of a registry entry; `creating` never counts.
pub fn sesion_de(entrada: &Value) -> Option<String> {
    match entrada {
        Value::String(s) => {
            if s.is_empty() {
                None
            } else {
                Some(s.clone())
            }
        }
        Value::Object(mapa) => {
            if mapa.get("creating").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            mapa.get("id").and_then(Value::as_str).map(str::to_string)
        }
        _ => None,
    }
}

/// Writable mailboxes outside `dev-*`: roles plus registered sessions.
pub fn nombres_validos(
    po: &str,
    tecnica: &str,
    asistente: &str,
    sesiones: &HashMap<String, String>,
) -> HashSet<String> {
    let mut validos = HashSet::from([po.to_string(), tecnica.to_string(), asistente.to_string()]);
    validos.extend(sesiones.keys().cloned());
    validos
}

/// Quick upper bounds, in order: length, char counts, blocks.
fn proporciones(a: &str, b: &str) -> Option<f64> {
    let (la, lb) = (a.chars().count(), b.chars().count());
    if la == 0 || lb == 0 || (2.0 * la.min(lb) as f64 / (la + lb) as f64) < 0.3 {
        return None;
    }
    let mut sobran: HashMap<char, usize> = HashMap::new();
    for c in b.chars() {
        *sobran.entry(c).or_insert(0) += 1;
    }
    let mut van = 0;
    for c in a.chars() {
        if sobran.get(&c).copied().unwrap_or(0) > 0 {
            sobran.entry(c).and_modify(|n| *n -= 1);
            van += 1;
        }
    }
    if (2.0 * van as f64 / (la + lb) as f64) < 0.3 {
        return None;
    }
    let tanto = ratio(a, b);
    (tanto >= 0.3).then_some(tanto)
}

/// Similarity ratio: twice the matching blocks over both.
fn ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let m: usize = bloques(&a, &b).iter().map(|bl| bl.2).sum();
    2.0 * m as f64 / (a.len() + b.len()) as f64
}

/// Matching blocks: longest match, then left and right of it.
fn bloques(a: &[char], b: &[char]) -> Vec<(usize, usize, usize)> {
    let mut salida = Vec::new();
    let mut pila = vec![(0, a.len(), 0, b.len())];
    while let Some((alo, ahi, blo, bhi)) = pila.pop() {
        if let Some((i, j, n)) = coincidencia_larga(a, alo, ahi, b, blo, bhi) {
            if alo < i && blo < j {
                pila.push((alo, i, blo, j));
            }
            if i + n < ahi && j + n < bhi {
                pila.push((i + n, ahi, j + n, bhi));
            }
            salida.push((i, j, n));
        }
    }
    salida.sort();
    salida
}

/// Longest contiguous match of `a[alo..ahi]` in `b[blo..bhi]`.
fn coincidencia_larga(
    a: &[char],
    alo: usize,
    ahi: usize,
    b: &[char],
    blo: usize,
    bhi: usize,
) -> Option<(usize, usize, usize)> {
    let mut mejor: Option<(usize, usize, usize)> = None;
    let mut largos: HashMap<usize, usize> = HashMap::new();
    for (i, &ca) in a.iter().enumerate().take(ahi).skip(alo) {
        let mut nuevos: HashMap<usize, usize> = HashMap::new();
        for (j, &cb) in b.iter().enumerate().take(bhi).skip(blo) {
            if ca != cb {
                continue;
            }
            let n = largos.get(&j.saturating_sub(1)).copied().unwrap_or(0) + 1;
            nuevos.insert(j, n);
            let (mi, mj, mn) = mejor.unwrap_or((i + 1, j + 1, 0));
            if n > mn || n == mn && (i + 1 - n, j + 1 - n) < (mi, mj) {
                mejor = Some((i + 1 - n, j + 1 - n, n));
            }
        }
        largos = nuevos;
    }
    mejor
}

/// Closest names: prefixes first, then `get_close_matches(n=3, cutoff=0.3)`.
/// Like it, the candidate is `seq1` and the word `seq2`: longest-match ties
/// break from that side, so the order is load-bearing.
#[must_use]
pub fn sugerencias(destino: &str, validos: &HashSet<String>) -> Vec<String> {
    let mut nombres: Vec<&str> = validos.iter().map(String::as_str).collect();
    nombres.sort();
    let prefijos: Vec<String> = nombres
        .iter()
        .filter(|n| n.starts_with(destino) || destino.starts_with(**n))
        .map(|n| (*n).to_string())
        .collect();
    let en_prefijos: HashSet<&str> = prefijos.iter().map(String::as_str).collect();
    let mut candidatos: Vec<(f64, &str)> = nombres
        .iter()
        .filter(|n| !en_prefijos.contains(**n))
        .filter_map(|n| proporciones(n, destino).map(|tanto| (tanto, *n)))
        .collect();
    // `heapq.nlargest` on `(score, name)`: score first, larger name on ties.
    candidatos.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.cmp(a.1))
    });
    let mut salida = prefijos;
    salida.extend(candidatos.into_iter().take(3).map(|(_, n)| n.to_string()));
    salida.truncate(3);
    salida
}

/// The refusal: same wording, same neighbours.
#[must_use]
pub fn error(destino: &str, validos: &HashSet<String>) -> String {
    let sug = sugerencias(destino, validos);
    let pista = if sug.is_empty() {
        String::new()
    } else {
        format!("; buzones válidos más parecidos: {}", sug.join(", "))
    };
    format!("destino '{destino}' sin sesión registrada ni rol válido{pista}")
}

/// A `PO-costos` alias never opens a ghost mailbox: it must name the role.
#[must_use]
pub fn alias_de_rol(destino: &str, po: &str) -> bool {
    relay_config::es_alias_de_rol(destino, po)
}

/// Whether `nombre` can name the mailbox file a reply is written to
/// (`<inbox>/<nombre>.md`): a valid mailbox name that is not a system
/// sender (system senders never receive). One criterion, both ways: a
/// `--re` reply may be written to a sender without a registered session
/// only when this holds, and an obligation opens only for a sender where
/// this holds — otherwise nobody could close it.
#[must_use]
pub fn tiene_buzon_posible(nombre: &str, es_sistema: bool) -> bool {
    relay_notify::format::is_valid_name(nombre) && !es_sistema
}

/// `store.send` gate: a role alias without a real mailbox refuses.
pub fn validar(destino: &str, po: &str, validos: &HashSet<String>) -> Result<(), String> {
    if alias_de_rol(destino, po) && !validos.contains(destino) {
        return Err(error(destino, validos));
    }
    Ok(())
}

/// A launch record of `inbox/.lanzar/log`: the fields the dev check reads.
#[derive(Debug, Clone, Default)]
pub struct Lanzamiento {
    pub id: String,
    pub sesion: String,
    pub estado: String,
    pub ticket: String,
    /// The whole launch record (`session`, `harness`, `dev`): what
    /// [`crate::reacciones::viveza_de`] reads.
    pub datos: serde_json::Value,
}

/// States that never own a `dev-` mailbox anymore: every final state in any
/// spelling ([`relay_log::consultas::es_final`], the one owner) plus the dev
/// phases that already ended (`verified` is in review, `finished` the legacy
/// queue end).
pub fn es_terminal(estado: &str) -> bool {
    relay_log::consultas::es_final(estado) || matches!(estado, "verified" | "finished")
}

/// Live dev behind `buzon` (`dev-<ticket>`): a standing request whose dev
/// lives (`viveza`, production: [`crate::reacciones::viveza_de`]; only
/// `Viva` counts, an unanswerable harness does not) and no terminal
/// receipt. Child sessions always write to `dev-<ticket>`; a PM-owned
/// mailbox never equals one, so the ticket decides.
pub fn dev_vivo(
    buzon: &str,
    lanzamientos: &[Lanzamiento],
    procesados: &HashSet<String>,
    viveza: &dyn Fn(&serde_json::Value) -> crate::reacciones::Viveza,
    recibo_terminal: &dyn Fn(&str) -> bool,
) -> bool {
    let Some(ticket) = buzon.strip_prefix("dev-") else {
        return false;
    };
    for pedido in lanzamientos {
        if pedido.sesion.is_empty() || procesados.contains(&pedido.sesion) {
            continue;
        }
        if es_terminal(&pedido.estado) || pedido.ticket != ticket {
            continue;
        }
        if viveza(&pedido.datos) != crate::reacciones::Viveza::Viva {
            continue;
        }
        if !pedido.id.is_empty() && recibo_terminal(&pedido.id) {
            continue;
        }
        return true;
    }
    false
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    fn validos() -> HashSet<String> {
        HashSet::from([
            "PO".to_string(),
            "PM-jefe".to_string(),
            "PM-tec".to_string(),
            "PM-x".to_string(),
            "PM-otra".to_string(),
            "PM-vieja".to_string(),
        ])
    }

    #[test]
    fn sugerencias_iguales_que_python() {
        let casos = [
            ("PM-fantasma", vec!["PM-otra", "PM-tec", "PM-jefe"]),
            ("PO-otro", vec!["PO", "PM-otra", "PM-tec"]),
            ("PM-otro", vec!["PM-otra", "PM-tec", "PM-x"]),
            ("PM-x", vec!["PM-x", "PM-tec", "PM-otra"]),
            ("PM-jefe", vec!["PM-jefe", "PM-tec", "PM-x"]),
            ("check", vec!["PM-tec"]),
        ];
        for (destino, esperadas) in casos {
            assert_eq!(
                sugerencias(destino, &validos()),
                esperadas
                    .into_iter()
                    .map(str::to_string)
                    .collect::<Vec<_>>(),
                "{destino}"
            );
        }
        assert!(sugerencias("dev-9", &validos()).is_empty());
    }

    #[test]
    fn sin_registro_es_registro_vacio() {
        let dir = tempfile::Builder::new()
            .prefix("destinatario-registro-")
            .tempdir()
            .expect("tempdir");
        assert!(registro(dir.path()).expect("falta").is_empty());
    }
}
