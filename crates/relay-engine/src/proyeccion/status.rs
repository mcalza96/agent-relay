//! STATUS tables: board rows, written states and archived tickets.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::Path;

use relay_core::status_table::{board_rows, cells};

use super::rutas::glob_simple;

/// Lane of a read-only ticket.
pub const SOLO_LECTURA: &str = "solo lectura";

/// The normalized lane of the ticket's only row in `epic-*/STATUS.md`;
/// `None` without exactly one row.
#[must_use]
pub fn lane(gestion: &Path, ticket: &str) -> Option<String> {
    let filas: Vec<_> = board_rows(gestion)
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
                if !linea.trim().ends_with('|') {
                    continue;
                }
                let Some(celdas) = cells(linea) else {
                    continue;
                };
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
    use relay_core::status_table::STATE_CELL;

    fn gestion_con(status: &str) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let epica = t.path().join("epic-test");
        std::fs::create_dir_all(&epica).unwrap();
        std::fs::write(epica.join("STATUS.md"), status).unwrap();
        t
    }

    fn row_cells(status: &str, ticket: &str) -> Vec<String> {
        let t = gestion_con(status);
        board_rows(t.path())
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
