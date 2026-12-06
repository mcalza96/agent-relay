//! Hand-written decisions: deps, lanes, new rows, candidates.
#![forbid(unsafe_code)]

use super::{
    celdas, citas, es_ticket, estado_de, rechazo, Error, CONOCIDOS, DERIVADOS, MANUALES, MAX_CELDA,
};

/// Parse an `A,B,C` dependency argument (`—`/empty = none).
pub fn deps_de_argumento(ticket: &str, deps: &str) -> Result<Vec<String>, Error> {
    if deps.trim().is_empty() || deps.trim() == "—" || deps.trim() == "-" {
        return Ok(Vec::new());
    }
    let mut ids = Vec::new();
    for parte in deps.split([',', ';']) {
        let tok = parte.trim();
        if tok.is_empty() {
            continue;
        }
        if !es_dependencia(tok) {
            return Err(rechazo(format!(
                "{ticket}: «{tok}» no es un ID de ticket válido"
            )));
        }
        if !ids.contains(&tok.to_string()) {
            ids.push(tok.to_string());
        }
    }
    if ids.contains(&ticket.to_string()) {
        return Err(rechazo(format!(
            "{ticket}: ciclo directo: no puede depender de sí mismo"
        )));
    }
    Ok(ids)
}

/// A dependency id: `DEP_ID_RE` (`A`, `A-B`, `Q-1`).
#[must_use]
pub fn es_dependencia(texto: &str) -> bool {
    let mut grupos = texto.split('-');
    let primero = grupos.next().unwrap_or("");
    if primero.is_empty()
        || !primero
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase())
        || !primero
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return false;
    }
    let resto: Vec<&str> = grupos.collect();
    if resto.is_empty() {
        return false;
    }
    resto.iter().all(|g| {
        !g.is_empty()
            && g.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    })
}

/// A lane owner (`PM-<nombre>`).
#[must_use]
pub fn es_pm(pm: &str) -> bool {
    pm.strip_prefix("PM-")
        .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// Validate a `reasignar` call; the message quotes the rejected value.
pub fn validar_pm(ticket: &str, pm: &str) -> Result<(), Error> {
    if !es_pm(pm.trim()) {
        return Err(rechazo(format!(
            "{ticket}: PM inválido '{}' (se espera PM-<nombre>)",
            pm.trim()
        )));
    }
    Ok(())
}

/// Validate an `alta` row before the board file is touched.
pub fn fila_alta(
    ticket: &str,
    titulo: &str,
    pm: &str,
    depende: &str,
    hoy: Option<&str>,
    ahora: &str,
    rel: &str,
) -> Result<String, Error> {
    if !es_ticket(ticket) {
        return Err(rechazo(format!("{ticket}: ID de ticket inválido")));
    }
    if titulo.contains('|') && !titulo_escapado(titulo) {
        return Err(rechazo(format!(
            "{ticket}: el título tiene un | sin escapar; escríbelo como \\|"
        )));
    }
    if pm.trim().is_empty() {
        return Err(rechazo(format!("{ticket}: falta --pm")));
    }
    let actualizado = hoy.unwrap_or(ahora);
    let fecha = hoy.unwrap_or_else(|| ahora.get(..10).unwrap_or(ahora));
    Ok(format!(
        "| {ticket} {titulo} | {pm} | {depende} | pending {fecha} | — | {rel} | {actualizado} |",
        pm = pm.trim(),
        depende = if depende.is_empty() { "—" } else { depende },
    ))
}

fn titulo_escapado(titulo: &str) -> bool {
    // `CELDA.search`: any unescaped pipe fails the title.
    let mut anterior = '\0';
    for c in titulo.chars() {
        if c == '|' && anterior != '\\' {
            return false;
        }
        anterior = c;
    }
    true
}

/// The outcome of writing one manual decision (`_escribir_decision`).
#[derive(Debug, PartialEq, Eq)]
pub struct Decision {
    /// New cell text for the state column.
    pub texto: String,
    /// New Updated value.
    pub actualizado: String,
    /// The state the row had before.
    pub anterior: String,
}

/// Validate and build a hand-written decision over the row's live cells.
pub fn decidir(
    ticket: &str,
    celdas_actuales: &[String],
    estado: &str,
    nota: Option<&str>,
    hoy: Option<&str>,
    ahora: &str,
    verbo: &str,
) -> Result<Decision, Error> {
    let actual =
        estado_de(celdas_actuales.get(3).map(String::as_str).unwrap_or("")).ok_or_else(|| {
            rechazo(format!(
                "{ticket}: la fila dice «{}», fuera del flujo; corrígela a mano a uno de: {}",
                celdas_actuales.get(3).map(String::as_str).unwrap_or(""),
                CONOCIDOS.join(", ")
            ))
        })?;
    if actual == "dropped" {
        return Err(rechazo(format!(
            "{ticket}: dropped es final (los derivados se recalculan, no se escriben)"
        )));
    }
    if verbo == "reactivar" && actual != "deferred" {
        return Err(rechazo(format!(
            "{ticket}: reactivar solo sale de deferred (la fila está en «{actual}»)"
        )));
    }
    if verbo == "reactivar" && nota.unwrap_or("").trim().is_empty() {
        return Err(rechazo(format!(
            "{ticket}: reactivar exige --nota con el porqué"
        )));
    }
    let actualizado = hoy.unwrap_or(ahora).to_string();
    let fecha = hoy.unwrap_or_else(|| ahora.get(..10).unwrap_or(ahora));
    let base = nota
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut vistas = citas(&format!("{estado} {fecha} {base}"));
    let mut cola = base.clone();
    for cita in citas(celdas_actuales.get(3).map(String::as_str).unwrap_or("")) {
        if !vistas.contains(&cita) {
            vistas.push(cita.clone());
            if cola.is_empty() {
                cola = cita;
            } else {
                cola.push(' ');
                cola.push_str(&cita);
            }
        }
    }
    let mut texto = format!("{estado} {fecha}");
    if !cola.trim().is_empty() {
        texto.push_str(&format!(" ({})", cola.trim()));
    }
    if texto.chars().count() > MAX_CELDA {
        return Err(rechazo(format!(
            "{ticket}: la celda State quedaría en {} caracteres (máximo {MAX_CELDA}); la historia va al reporte del ticket, no a la celda",
            texto.chars().count()
        )));
    }
    Ok(Decision {
        texto: texto.replace('|', "\\|"),
        actualizado,
        anterior: actual,
    })
}

/// Validate a `marcar` call before anything is written.
pub fn validar_marcar(ticket: &str, nuevo: &str, nota: Option<&str>) -> Result<(), Error> {
    if DERIVADOS.contains(&nuevo) {
        return Err(rechazo(format!(
            "{ticket}: {nuevo} se deriva de los recibos y de main; no se escribe a mano"
        )));
    }
    if !MANUALES.contains(&nuevo) {
        return Err(rechazo(format!(
            "«{nuevo}» no es un estado a mano; usa uno de: {} ({} se derivan)",
            MANUALES.join(", "),
            DERIVADOS.join(", ")
        )));
    }
    if nuevo == "dropped" && nota.unwrap_or("").trim().is_empty() {
        return Err(rechazo(format!(
            "{ticket}: {nuevo} exige --nota con el porqué"
        )));
    }
    Ok(())
}

/// One row of a board file that may need a derived rewrite (`_diferencias`).
#[derive(Debug, PartialEq, Eq)]
pub struct Candidata {
    /// Line index inside the file.
    pub indice: usize,
    /// Ticket id (first cell up to the first space).
    pub ticket: String,
    /// Full parsed cells of the row.
    pub celdas: Vec<String>,
}

/// Rows whose state column is derived, skipping headers and stray tables.
#[must_use]
pub fn candidatas(contenido: &str) -> Vec<Candidata> {
    let mut salida = Vec::new();
    let mut columna_estado = false;
    for (i, linea) in contenido.split('\n').enumerate() {
        let Some(cs) = celdas(linea) else { continue };
        if cs.is_empty() {
            continue;
        }
        if cs[0].trim().to_lowercase() == "ticket" {
            columna_estado = cs.get(3).is_some_and(|c| {
                c.trim().to_lowercase() == "state" || c.trim().to_lowercase() == "estado"
            });
            continue;
        }
        if !columna_estado || cs[0].is_empty() || cs.iter().all(|c| c.chars().all(|ch| ch == '-')) {
            continue;
        }
        let ticket = cs[0].split(' ').next().unwrap_or("").to_string();
        salida.push(Candidata {
            indice: i,
            ticket,
            celdas: cs,
        });
    }
    salida
}

/// Flags of rows with an unrecognized state (`revisar`).
#[must_use]
pub fn revisar(ruta: &str, contenido: &str) -> Vec<String> {
    let mut flags = Vec::new();
    for (i, linea) in contenido.split('\n').enumerate() {
        let Some(cs) = celdas(linea) else { continue };
        if cs.is_empty()
            || cs[0] == "Ticket"
            || cs[0].is_empty()
            || cs.iter().all(|c| {
                let t = c.trim();
                !t.is_empty() && t.chars().all(|ch| ch == '-')
            })
        {
            continue;
        }
        if cs.len() >= 4 && estado_de(&cs[3]).is_none() {
            flags.push(format!(
                "{ruta}:{}: {}: la fila dice «{}», fuera del flujo (usa uno de: {})",
                i + 1,
                recorta_celda(&cs[0], 40).trim(),
                recorta_celda(cs[3].trim(), 80),
                CONOCIDOS.join(", ")
            ));
        }
    }
    flags
}

/// First `n` chars of a cell (`celda[:n]`), without splitting UTF-8.
fn recorta_celda(celda: &str, n: usize) -> String {
    celda.chars().take(n).collect()
}
