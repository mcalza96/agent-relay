//! The one reader of the board's `epic-*/STATUS.md` tables: how a row
//! splits into cells, which rows are tickets, and where the written state
//! sits. Every crate that reads the board goes through here; each used to
//! carry its own split (seven copies that disagreed on `\|`).

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// Cell where every reader expects the written state (`Estado`).
pub const STATE_CELL: usize = 3;

/// Cells of a `| a | b |` table row, trimmed, with `\|` read as a literal
/// `|` inside its cell. `None` for a line that is not a table row.
#[must_use]
pub fn cells(line: &str) -> Option<Vec<String>> {
    let text = line.trim();
    if !text.starts_with('|') {
        return None;
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            current.push('|');
            chars.next();
        } else if c == '|' {
            parts.push(current.trim().to_string());
            current = String::new();
        } else {
            current.push(c);
        }
    }
    parts.push(current.trim().to_string());
    if parts.first().is_some_and(String::is_empty) {
        parts.remove(0);
    }
    if parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    (!parts.is_empty()).then_some(parts)
}

/// Position of the `Estado` column in a header row, if `cells` is one.
/// A data row never holds a cell that is literally "estado".
fn header_state_index(cells: &[String]) -> Option<usize> {
    cells.iter().position(|c| {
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
fn move_state_to_cell_3(mut cells: Vec<String>, state_at: Option<usize>) -> Vec<String> {
    let Some(i) = state_at.filter(|&i| i != STATE_CELL && i < cells.len()) else {
        return cells;
    };
    let cell = cells.remove(i);
    while cells.len() < STATE_CELL {
        cells.push(String::new());
    }
    cells.insert(STATE_CELL, cell);
    cells
}

/// Ticket id at the start of a first cell: `ABC-12-x rest` → `ABC-12-x`.
fn ticket_id(first: &str) -> Option<String> {
    let bytes = first.as_bytes();
    let word = |mut k: usize| {
        let start = k;
        while k < bytes.len() && bytes[k].is_ascii_alphanumeric() {
            k += 1;
        }
        (k > start).then_some(k)
    };
    let mut end = word(0)?;
    while bytes.get(end) == Some(&b'-') {
        match word(end + 1) {
            Some(k) => end = k,
            None => break,
        }
    }
    Some(first[..end].to_string())
}

/// Ticket rows of one `STATUS.md` text: (ticket, cells). The `Estado`
/// column is found by the table's header and always lands in cell 3;
/// without a header the row is returned as is.
#[must_use]
pub fn ticket_rows(text: &str) -> Vec<(String, Vec<String>)> {
    let mut rows = Vec::new();
    // Each table can order its columns differently: the last header seen
    // says where `Estado` is for the rows that follow it.
    let mut state_at = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if !(trimmed.starts_with('|') && trimmed.ends_with('|')) {
            continue;
        }
        let Some(row) = cells(line) else {
            continue;
        };
        if let Some(i) = header_state_index(&row) {
            state_at = Some(i);
            continue;
        }
        if row
            .first()
            .is_some_and(|c| c.eq_ignore_ascii_case("ticket"))
        {
            continue;
        }
        let first = row.first().cloned().unwrap_or_default();
        if let Some(ticket) = ticket_id(&first) {
            rows.push((ticket, move_state_to_cell_3(row, state_at)));
        }
    }
    rows
}

/// The `epic-*` directories of `gestion` holding a `STATUS.md`, sorted.
#[must_use]
pub fn epic_dirs(gestion: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(gestion)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("epic-"))
                && p.join("STATUS.md").is_file()
        })
        .collect();
    dirs.sort();
    dirs
}

/// Every ticket row of the board: (epic, ticket, cells), epics in path
/// order, the state in [`STATE_CELL`].
#[must_use]
pub fn board_rows(gestion: &Path) -> Vec<(String, String, Vec<String>)> {
    let mut rows = Vec::new();
    for epic in epic_dirs(gestion) {
        let Ok(text) = std::fs::read_to_string(epic.join("STATUS.md")) else {
            continue;
        };
        let name = epic
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        for (ticket, row) in ticket_rows(&text) {
            rows.push((name.clone(), ticket, row));
        }
    }
    rows
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_row_splits_on_unescaped_pipes_only() {
        assert_eq!(
            cells("| a \\| b | c |"),
            Some(vec!["a | b".to_string(), "c".to_string()])
        );
        assert_eq!(cells("| a | |"), Some(vec!["a".to_string(), String::new()]));
        assert_eq!(cells("no row"), None);
    }

    #[test]
    fn the_state_column_lands_in_cell_3_by_header() {
        let text = "| Ticket | Estado | Lane |\n|---|---|---|\n| T-1 x | closed | a |\n";
        let rows = ticket_rows(text);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "T-1");
        assert_eq!(rows[0].1[STATE_CELL], "closed");
    }

    #[test]
    fn the_board_walks_only_epics_with_a_status_file_in_order() {
        let dir = tempfile::tempdir().unwrap();
        for (epic, row) in [
            ("epic-b", "| B-1 | x | y | pending |"),
            ("epic-a", "| A-1 | x | y | closed |"),
        ] {
            std::fs::create_dir_all(dir.path().join(epic)).unwrap();
            std::fs::write(dir.path().join(epic).join("STATUS.md"), row).unwrap();
        }
        std::fs::create_dir_all(dir.path().join("epic-c")).unwrap();
        let rows = board_rows(dir.path());
        let tickets: Vec<_> = rows
            .iter()
            .map(|(e, t, _)| (e.as_str(), t.as_str()))
            .collect();
        assert_eq!(tickets, [("epic-a", "A-1"), ("epic-b", "B-1")]);
    }
}
