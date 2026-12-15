//! STATUS tables: board rows, written states and archived tickets.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::Path;

use super::rutas::glob_simple;

/// Lane of a read-only ticket.
pub const SOLO_LECTURA: &str = "solo lectura";

/// The normalized lane of the ticket's only row in `epic-*/STATUS.md`;
/// `None` without exactly one row.
#[must_use]
pub fn lane(gestion: &Path, ticket: &str) -> Option<String> {
    let filas: Vec<_> = filas_status(gestion)
        .into_iter()
        .filter(|(_, t, _)| t == ticket)
        .collect();
    let [(_, _, celdas)] = filas.as_slice() else {
        return None;
    };
    let celda = celdas.get(1)?.trim_matches(|c| c == '*' || c == ' ');
    Some(
        celda
            .to_lowercase()
            .replace('-', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Cell where every reader expects the written state (`Estado`).
pub const STATE_CELL: usize = 3;

/// Position of the `Estado` column in a header row, if `celdas` is one.
/// A data row never holds a cell that is literally "estado".
fn header_state_index(celdas: &[String]) -> Option<usize> {
    celdas.iter().position(|c| {
        c.trim()
            .trim_matches('*')
            .trim()
            .eq_ignore_ascii_case("estado")
    })
}

/// Moves the `Estado` cell to [`STATE_CELL`] so each reader can keep
/// asking for cell 3 whatever the board's column order is
/// (`Linea|PM|Fase|Lane|Estado` has it at 4, `epic-mensajes` at 2). Without
/// a header, or with `Estado` already at 3, the row is returned as is.
fn move_state_to_cell_3(mut celdas: Vec<String>, state_at: Option<usize>) -> Vec<String> {
    let Some(i) = state_at.filter(|&i| i != STATE_CELL && i < celdas.len()) else {
        return celdas;
    };
    let cell = celdas.remove(i);
    while celdas.len() < STATE_CELL {
        celdas.push(String::new());
    }
    celdas.insert(STATE_CELL, cell);
    celdas
}

/// Normalized rows of one `STATUS.md` text: (ticket, cells). The `Estado`
/// column is found by the table's header and always lands in cell 3 (see
/// [`move_state_to_cell_3`]); without a header the row is returned as is.
pub fn ticket_rows(texto: &str) -> Vec<(String, Vec<String>)> {
    let mut filas = Vec::new();
    // Each table can order its columns differently: the last header
    // seen says where `Estado` is for the rows that follow it.
    let mut state_at = None;
    for linea in texto.lines() {
        if !es_fila(linea) {
            continue;
        }
        let celdas = celdas_de(linea);
        if let Some(i) = header_state_index(&celdas) {
            state_at = Some(i);
            continue;
        }
        if celdas.first().is_some_and(|c| c.to_lowercase() == "ticket") {
            continue;
        }
        let primero = celdas.first().cloned().unwrap_or_default();
        if let Some(ticket) = id_ticket(&primero) {
            filas.push((ticket, move_state_to_cell_3(celdas, state_at)));
        }
    }
    filas
}

/// One board row: (epic, ticket, cells). The `Estado` column is found by
/// the table's header and always lands in cell 3 (see [`move_state_to_cell_3`]).
pub fn filas_status(gestion: &Path) -> Vec<(String, String, Vec<String>)> {
    let mut filas = Vec::new();
    let patron = gestion.join("epic-*");
    let epicas = glob_simple(&patron).unwrap_or_default();
    for epica in epicas {
        let ruta = epica.join("STATUS.md");
        let texto = match std::fs::read_to_string(&ruta) {
            Ok(t) => t,
            Err(_) => continue,
        };
        let nombre = epica
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        for (ticket, celdas) in ticket_rows(&texto) {
            filas.push((nombre.clone(), ticket, celdas));
        }
    }
    filas
}

fn es_fila(linea: &str) -> bool {
    let t = linea.trim();
    t.starts_with('|') && t.ends_with('|')
}

/// Split a STATUS row on unescaped pipes.
pub fn celdas_de(linea: &str) -> Vec<String> {
    let t = linea.trim();
    let dentro = t
        .strip_prefix('|')
        .and_then(|s| s.strip_suffix('|'))
        .unwrap_or(t);
    let mut celdas = Vec::new();
    let mut actual = String::new();
    let mut chars = dentro.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            actual.push('|');
            chars.next();
        } else if c == '|' {
            celdas.push(actual.trim().to_string());
            actual = String::new();
        } else {
            actual.push(c);
        }
    }
    celdas.push(actual.trim().to_string());
    celdas
}

/// Ticket id of the first cell (prefix match).
fn id_ticket(primera: &str) -> Option<String> {
    let bytes = primera.as_bytes();
    let mut j = 0;
    while j < bytes.len() && (bytes[j] as char).is_ascii_alphanumeric() {
        j += 1;
    }
    if j == 0 {
        return None;
    }
    loop {
        if bytes.get(j) != Some(&b'-') {
            break;
        }
        let mut k = j + 1;
        let mut len = 0;
        while k < bytes.len() && (bytes[k] as char).is_ascii_alphanumeric() {
            k += 1;
            len += 1;
        }
        if len == 0 {
            break;
        }
        j = k;
    }
    if j == 0 {
        return None;
    }
    Some(primera[..j].to_string())
}

/// Written state of a cell (`closed (auto: …)` → `closed`).
pub fn estado_escrito(celda: &str) -> Option<String> {
    let texto = celda.trim().trim_matches('*').trim();
    for estado in [
        "in progress",
        "reported",
        "returned",
        "deferred",
        "dropped",
        "closed",
        "pending",
        // `open` rows are launchable too.
        "open",
    ] {
        if let Some(resto) = texto.get(..estado.len()) {
            if resto.eq_ignore_ascii_case(estado)
                && texto[estado.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !(c == '_' || c.is_alphanumeric() || c == '-'))
            {
                return Some(estado.to_string());
            }
        }
    }
    None
}

pub(crate) fn celda(celdas: &[String], i: usize) -> &str {
    celdas.get(i).map(String::as_str).unwrap_or("")
}

/// `(tickets in STATUS-archivo, tickets in STATUS vivo)` — only the first is used.
pub fn tickets_de_status(gestion: &Path) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut archivados = BTreeSet::new();
    let mut vivos = BTreeSet::new();
    let patron = gestion.join("epic-*");
    let epicas = glob_simple(&patron).unwrap_or_default();
    for epica in epicas {
        let entradas = match std::fs::read_dir(&epica) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        for entrada in entradas.filter_map(|e| e.ok()) {
            let nombre = entrada.file_name().to_string_lossy().into_owned();
            if !nombre.starts_with("STATUS") || !nombre.ends_with(".md") {
                continue;
            }
            let destino = if nombre.ends_with("-archivo.md") {
                &mut archivados
            } else if nombre == "STATUS.md" {
                &mut vivos
            } else {
                continue;
            };
            let texto = match std::fs::read_to_string(entrada.path()) {
                Ok(t) => t,
                Err(_) => continue,
            };
            for linea in texto.lines() {
                if !es_fila(linea) {
                    continue;
                }
                let celdas = celdas_de(linea);
                let primera = celdas.first().cloned().unwrap_or_default();
                if let Some(id) = id_archivo(&primera) {
                    destino.insert(id);
                }
            }
        }
    }
    (archivados, vivos)
}

/// Strict archive id: hyphenated ticket-id prefix of the first token.
fn id_archivo(primera: &str) -> Option<String> {
    let token = primera.split_whitespace().next().unwrap_or("");
    let len = relay_core::ticket_id::largo_id(token.as_bytes())?;
    let id = &token[..len];
    id.contains('-').then(|| id.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn gestion_con(status: &str) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let epica = t.path().join("epic-test");
        std::fs::create_dir_all(&epica).unwrap();
        std::fs::write(epica.join("STATUS.md"), status).unwrap();
        t
    }

    fn row_cells(status: &str, ticket: &str) -> Vec<String> {
        let t = gestion_con(status);
        filas_status(t.path())
            .into_iter()
            .find(|(_, id, _)| id == ticket)
            .map(|(_, _, c)| c)
            .unwrap()
    }

    fn state(celdas: &[String]) -> Option<String> {
        estado_escrito(celdas.get(STATE_CELL).map_or("", String::as_str))
    }

    #[test]
    fn state_in_cell_3_reads_as_before() {
        let c = row_cells(
            "| Ticket | PM | Fase | Estado |\n|---|---|---|---|\n| A-1 | PM-x | f | closed |\n",
            "A-1",
        );
        assert_eq!(state(&c).as_deref(), Some("closed"));
    }

    #[test]
    fn state_in_cell_4_after_lane_moves_to_3() {
        // epic-optimizacion: Linea|PM|Fase|Lane|Estado
        let c = row_cells(
            "| Linea | PM | Fase | Lane | Estado |\n|---|---|---|---|---|\n\
             | D-319 | PM-calidad | f | skill agent-relay fix/x | closed |\n",
            "D-319",
        );
        assert_eq!(state(&c).as_deref(), Some("closed"));
        assert_eq!(c[1], "PM-calidad");
    }

    #[test]
    fn state_in_cell_2_moves_to_3() {
        // epic-mensajes: Ticket|PM|Estado
        let c = row_cells(
            "| Ticket | PM | Estado |\n|---|---|---|\n| MSG-1 | PM-mensajes | in progress |\n",
            "MSG-1",
        );
        assert_eq!(state(&c).as_deref(), Some("in progress"));
        assert_eq!(c[1], "PM-mensajes");
    }

    #[test]
    fn each_table_uses_its_own_header() {
        let c = row_cells(
            "| Ticket | PM | Fase | Estado |\n|---|---|---|---|\n| A-1 | PM-x | f | pending |\n\n\
             | Linea | PM | Fase | Lane | Estado |\n|---|---|---|---|---|\n\
             | B-2 | PM-y | f | pm/b | closed |\n",
            "B-2",
        );
        assert_eq!(state(&c).as_deref(), Some("closed"));
    }

    #[test]
    fn without_header_cells_stay_as_they_were() {
        let c = row_cells("| A-1 | PM-x | f | reported |\n", "A-1");
        assert_eq!(state(&c).as_deref(), Some("reported"));
    }
}
