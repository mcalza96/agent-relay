//! Manual board writes: validation and cell text, no IO.
//!
//! Ports the pure half of `board/status.py::marcar`, `reactivar`, `alta`,
//! `depende` and `reasignar` (`_texto_auto`, `_deps_de_argumento`, the
//! `DERIVADOS`/`MANUALES`/`CON_NOTA` rules and the `MAX_CELDA` cap). IO
//! stays in [`crate::escribir`] and the CLI layer.
#![forbid(unsafe_code)]

use thiserror::Error;

use crate::derivar::{DERIVADOS, MANUALES};
use crate::filas::es_ticket;

/// Longest cell the board keeps (`status.MAX_CELDA`; history goes to the ticket report).
pub const MAX_CELDA: usize = 200;

/// A refused manual write, with the recipe (`ValueError` in Python).
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MandoError {
    /// The write is refused; the message tells how to do it right.
    #[error("{0}")]
    Receta(String),
}

fn receta(mensaje: impl Into<String>) -> MandoError {
    MandoError::Receta(mensaje.into())
}

/// Validate `marcar`: only manual states, `dropped` needs a reason.
pub fn validar_marcar(ticket: &str, nuevo: &str, nota: &str) -> Result<(), MandoError> {
    if DERIVADOS.contains(&nuevo) {
        return Err(receta(format!(
            "{ticket}: {nuevo} se deriva de los recibos y de main; no se escribe a mano"
        )));
    }
    if !MANUALES.contains(&nuevo) {
        return Err(receta(format!(
            "«{nuevo}» no es un estado a mano; usa uno de: {} ({} se derivan)",
            MANUALES.join(", "),
            DERIVADOS.join(", "),
        )));
    }
    if nuevo == "dropped" && nota.trim().is_empty() {
        return Err(receta(format!(
            "{ticket}: dropped exige --nota con el porqué"
        )));
    }
    Ok(())
}

/// Validate `reactivar`: only out of `deferred`, always with a reason.
pub fn validar_reactivar(ticket: &str, actual: &str, nota: &str) -> Result<(), MandoError> {
    if nota.trim().is_empty() {
        return Err(receta(format!(
            "{ticket}: reactivar exige --nota con el porqué"
        )));
    }
    if actual != "deferred" {
        return Err(receta(format!(
            "{ticket}: reactivar solo sale de deferred (la fila está en «{actual}»)"
        )));
    }
    Ok(())
}

/// Owner-decision citations the cell keeps (`_EXCEPCION_RE`, hand-matched:
/// no `regex` crate in the workspace).
///
/// `[decisión-dueño] M-NNN` in any accent/case spelling, and
/// `decisiones/<archivo>.md` paths. Order Kept, no duplicates.
fn citas_en(texto: &str) -> Vec<String> {
    let mut citas = Vec::new();
    let mut cita = |c: String| {
        if !c.is_empty() && !citas.contains(&c) {
            citas.push(c);
        }
    };
    let bajo = texto.to_lowercase();
    // `[…] M-NNN`: the bracket must open with `decisi` and mention `due`.
    let mut i = 0;
    while let Some(rel) = bajo[i..].find('[') {
        let ini = i + rel;
        let Some(fin) = bajo[ini..].find(']') else {
            break;
        };
        let fin = ini + fin;
        let dentro = &bajo[ini + 1..fin];
        let mut j = fin + 1;
        while bajo
            .as_bytes()
            .get(j)
            .is_some_and(|b| b.is_ascii_whitespace())
        {
            j += 1;
        }
        let mut k = j + 1;
        if bajo.as_bytes().get(j) == Some(&b'm') && bajo.as_bytes().get(j + 1) == Some(&b'-') {
            k = j + 2;
            while bajo.as_bytes().get(k).is_some_and(|b| b.is_ascii_digit()) {
                k += 1;
            }
        }
        if dentro.starts_with("decisi") && dentro.contains("due") && k > j + 2 {
            cita(texto.get(ini..k).unwrap_or_default().to_string());
        }
        i = fin + 1;
    }
    // `decisiones/<ruta>.md`.
    let prefijo = "decisiones/";
    i = 0;
    while let Some(rel) = bajo[i..].find(prefijo) {
        let ini = i + rel;
        let mut j = ini + prefijo.len();
        while bajo
            .as_bytes()
            .get(j)
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-'))
        {
            j += 1;
        }
        let tramo = bajo.get(ini..j).unwrap_or_default();
        if let Some(fin) = tramo.rfind(".md") {
            cita(
                texto
                    .get(ini..ini + fin + 3)
                    .unwrap_or_default()
                    .to_string(),
            );
            i = ini + fin + 3;
        } else {
            i = j.max(ini + 1);
        }
    }
    citas
}

/// Derived cell (`status._texto_auto`): `<estado> (auto: <motivo>) <fecha>`,
/// keeping the owner citations of the previous cell.
pub fn texto_auto(
    derivado: &str,
    motivo: &str,
    hoy: &str,
    anterior: &str,
) -> Result<String, MandoError> {
    let mut texto = format!("{derivado} (auto: {motivo}) {hoy}");
    let vistas = citas_en(&texto);
    for cita in citas_en(anterior) {
        if !vistas.contains(&cita) {
            texto.push(' ');
            texto.push_str(&cita);
        }
    }
    if texto.chars().count() > MAX_CELDA {
        return Err(receta(format!(
            "la celda de estado quedaría en {} caracteres (máximo {MAX_CELDA}); la historia va al reporte del ticket",
            texto.chars().count(),
        )));
    }
    Ok(texto.replace('|', "\\|"))
}

/// Hand-decision cell (`_escribir_decision` text): `<estado> <hoy> (<nota>)`,
/// keeping the previous citations; `nota` is already whitespace-folded.
pub fn texto_decision(
    estado: &str,
    nota: &str,
    hoy: &str,
    anterior: &str,
) -> Result<String, MandoError> {
    let mut base = nota.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut vistas = citas_en(&format!("{estado} {hoy} {base}"));
    for cita in citas_en(anterior) {
        if !vistas.contains(&cita) {
            vistas.push(cita.clone());
            base = format!("{base} {cita}").trim().to_string();
        }
    }
    let texto = if base.is_empty() {
        format!("{estado} {hoy}")
    } else {
        format!("{estado} {hoy} ({base})")
    };
    if texto.chars().count() > MAX_CELDA {
        return Err(receta(format!(
            "la celda State quedaría en {} caracteres (máximo {MAX_CELDA}); la historia va al reporte del ticket, no a la celda",
            texto.chars().count(),
        )));
    }
    Ok(texto.replace('|', "\\|"))
}

/// `A,B,C` ids (or `—`/empty = none), in order without repeats.
///
/// Also refuses the direct self-cycle (`depende`); unknown deps are checked
/// by the caller, which reads the board.
pub fn deps_de_argumento(ticket: &str, deps: &str) -> Result<Vec<String>, MandoError> {
    let recortado = deps.trim();
    if recortado.is_empty() || recortado == "—" || recortado == "-" {
        return Ok(Vec::new());
    }
    let mut ids = Vec::new();
    for parte in recortado.split([',', ';']) {
        let tok = parte.trim();
        if tok.is_empty() {
            continue;
        }
        if !es_id_dep(tok) {
            return Err(receta(format!(
                "{ticket}: «{tok}» no es un ID de ticket válido"
            )));
        }
        if !ids.contains(&tok.to_string()) {
            ids.push(tok.to_string());
        }
    }
    if ids.iter().any(|id| id == ticket) {
        return Err(receta(format!(
            "{ticket}: ciclo directo: no puede depender de sí mismo"
        )));
    }
    Ok(ids)
}

/// `DEP_ID_RE`: `\b[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+\b`.
fn es_id_dep(texto: &str) -> bool {
    let b = texto.as_bytes();
    let mut j = 0;
    if !b.first().is_some_and(|c| c.is_ascii_uppercase()) {
        return false;
    }
    j += 1;
    while j < b.len() && b[j].is_ascii_uppercase() {
        j += 1;
    }
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    let mut grupos = 0;
    loop {
        if b.get(j) != Some(&b'-') {
            break;
        }
        let mut k = j + 1;
        let mut len = 0;
        while k < b.len() && (b[k].is_ascii_uppercase() || b[k].is_ascii_digit()) {
            k += 1;
            len += 1;
        }
        if len == 0 {
            return false;
        }
        j = k;
        grupos += 1;
    }
    grupos > 0 && j == b.len()
}

/// An unescaped pipe (`auto_close.CELDA`): splits the STATUS row.
fn tiene_tubo_sin_escapar(texto: &str) -> bool {
    let mut chars = texto.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == '|' {
            return true;
        }
    }
    false
}

/// Validate `alta`: known ticket id, a title without raw pipes, a PM.
///
/// The ticket file and header checks read the tree: the caller owns them.
pub fn validar_alta(ticket: &str, titulo: &str, pm: &str) -> Result<(), MandoError> {
    if !es_ticket(ticket) {
        return Err(receta(format!("{ticket}: ID de ticket inválido")));
    }
    if tiene_tubo_sin_escapar(titulo) {
        return Err(receta(format!(
            "{ticket}: el título tiene un | sin escapar; escríbelo como \\|"
        )));
    }
    if pm.trim().is_empty() {
        return Err(receta(format!("{ticket}: falta --pm")));
    }
    Ok(())
}

/// Validate the owning PM (`reasignar`): `PM-<nombre>`.
pub fn validar_pm(ticket: &str, pm: &str) -> Result<(), MandoError> {
    let pm = pm.trim();
    let resto = pm.strip_prefix("PM-").unwrap_or_default();
    let ok = !resto.is_empty() && resto.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !ok {
        return Err(receta(format!(
            "{ticket}: PM inválido {pm:?} (se espera PM-<nombre>)"
        )));
    }
    Ok(())
}

/// The `alta` row (`pending`, pipe-escaped); the caller writes and commits it.
#[must_use]
pub fn texto_fila_alta(
    ticket: &str,
    titulo: &str,
    pm: &str,
    depende: &str,
    hoy: &str,
    actualizado: &str,
    ruta_rel: &str,
) -> String {
    let depende = {
        let d = depende.trim();
        if d.is_empty() {
            "—"
        } else {
            d
        }
    };
    format!(
        "| {ticket} {} | {} | {depende} | pending {hoy} | — | {ruta_rel} | {actualizado} |",
        titulo.replace('|', "\\|"),
        pm.trim(),
    )
}
