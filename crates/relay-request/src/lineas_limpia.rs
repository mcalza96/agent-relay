//! LINEA-CIERRE-LIMPIO point 4: a request is not queued on a line whose
//! branch carries commits of `dropped` or `closed` tickets outside main —
//! code the owner already discarded, which the next PR would carry along.
//!
//! Port of `launcher.launch.exigir_linea_para_lanzar` (RUST-66 tramo 3e). The
//! check went silent when MOTOR-PR-POR-PEDIDO (d7411b45) stopped calling
//! `pm_line`; it now runs when a request names a declared line.

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::Command;

use serde_json::Value;

const MAIN: &str = "refs/remotes/origin/main";
const INTEGRA: [&str; 3] = ["Revierte integra ", "Reintegra ", "Integra "];
const FINALES: [&str; 2] = ["dropped", "closed"];

fn git(project: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(project)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// The ticket a line commit names (`Integra T (request)`), if any.
#[must_use]
pub fn ticket_de_subject(subject: &str) -> Option<&str> {
    let resto = INTEGRA.iter().find_map(|p| subject.strip_prefix(p))?;
    let fin = resto
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
        .unwrap_or(resto.len());
    let ticket = &resto[..fin];
    ticket
        .chars()
        .next()
        .filter(char::is_ascii_alphanumeric)
        .map(|_| ticket)
}

/// Cells of a board row; `\|` stays inside its cell.
fn celdas(linea: &str) -> Option<Vec<String>> {
    let texto = linea.trim();
    if !texto.starts_with('|') {
        return None;
    }
    let mut cs = Vec::new();
    let mut actual = String::new();
    let mut previo = ' ';
    for c in texto.chars() {
        if c == '|' && previo != '\\' {
            cs.push(actual.trim().to_string());
            actual.clear();
        } else {
            actual.push(c);
        }
        previo = c;
    }
    cs.push(actual.trim().to_string());
    if cs.first().is_some_and(String::is_empty) {
        cs.remove(0);
    }
    if cs.last().is_some_and(String::is_empty) {
        cs.pop();
    }
    Some(cs)
}

/// The final state (`dropped`/`closed`) a state cell opens with.
fn estado_final(celda: &str) -> Option<&'static str> {
    let texto = celda.trim().trim_matches('*').trim();
    FINALES.into_iter().find(|e| {
        texto.strip_prefix(e).is_some_and(|resto| {
            !resto
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-')
        })
    })
}

/// `dropped`/`closed` when the ticket has exactly one live row in that state.
///
/// C5 helper: the reconcile reads the ticket's board state through it and
/// supersedes its commit-less requests when the ticket is already terminal.
#[must_use]
pub fn estado_del_ticket(gestion: &Path, ticket: &str) -> Option<&'static str> {
    let mut epicas: Vec<_> = std::fs::read_dir(gestion)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("epic-"))
        })
        .collect();
    epicas.sort();
    let mut filas = Vec::new();
    for epica in epicas {
        let Ok(texto) = std::fs::read_to_string(epica.join("STATUS.md")) else {
            continue;
        };
        for linea in texto.split('\n') {
            let Some(mut cs) = celdas(linea) else {
                continue;
            };
            let propia = cs.first().is_some_and(|c| {
                c == ticket || c.strip_prefix(ticket).is_some_and(|r| r.starts_with(' '))
            });
            if cs.len() >= 2 && propia {
                cs.resize(cs.len().max(4), String::new());
                filas.push(cs);
            }
        }
    }
    match filas.as_slice() {
        [fila] => estado_final(&fila[3]),
        _ => None,
    }
}

/// Refuses a line whose branch is gone or carries discarded tickets outside
/// main; returns the line record otherwise.
///
/// # Errors
/// The refusal text, naming the command that discards the line.
pub fn exigir_limpia(root: &Path, nombre: &str) -> Result<Value, String> {
    let ln = crate::lineas::leer(root, nombre)?;
    let texto = |k: &str| ln.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (project, branch) = (texto("project"), texto("branch"));
    let descartar = format!(
        "`relay dev_worktree linea descartar {} --linea {nombre} --motivo \"<motivo>\"`",
        root.display()
    );
    if git(
        &project,
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    )
    .is_err()
    {
        return Err(format!(
            "la línea {nombre} está abierta pero su rama {branch} no existe: complétala con {descartar}"
        ));
    }
    let main = git(&project, &["rev-parse", "--verify", MAIN])
        .map(|s| s.trim().to_string())
        .map_err(|_| "sin origin/main: no se puede verificar la línea".to_string())?;
    let log = git(
        &project,
        &[
            "log",
            "--first-parent",
            "--format=%H %s",
            &format!("{main}..{branch}"),
        ],
    )
    .map_err(|e| format!("no se pudo leer {branch} sobre main: {e}"))?;
    let gestion = texto("gestion");
    let sucios: Vec<String> = log
        .lines()
        .filter_map(|fila| fila.split_once(' ').map(|(_, s)| s))
        .filter(|s| !s.starts_with("Sincroniza "))
        .filter_map(|s| {
            let ticket = ticket_de_subject(s)?;
            estado_del_ticket(Path::new(&gestion), ticket).map(|_| format!("{ticket} («{s}»)"))
        })
        .collect();
    if sucios.is_empty() {
        return Ok(ln);
    }
    Err(format!(
        "la línea {nombre} arrastra commits de tickets {} fuera de main (están dropped o closed): \
         no se lanza en ella. Descártala con {descartar}, vuelve a abrirla y repite el lanzamiento",
        sucios.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ticket_comes_from_integra_subjects_only() {
        assert_eq!(ticket_de_subject("Integra T-1 (T-1--PM--1)"), Some("T-1"));
        assert_eq!(
            ticket_de_subject("Revierte integra RUST-9.b x"),
            Some("RUST-9.b")
        );
        assert_eq!(ticket_de_subject("Reintegra A"), Some("A"));
        assert_eq!(ticket_de_subject("Sincroniza main"), None);
        assert_eq!(ticket_de_subject("Integra -x"), None);
    }

    #[test]
    fn a_cell_opens_with_a_final_state_or_not() {
        assert_eq!(estado_final("**closed** (auto: x)"), Some("closed"));
        assert_eq!(estado_final("dropped — dup"), Some("dropped"));
        assert_eq!(estado_final("closed-ish"), None);
        assert_eq!(estado_final("in progress"), None);
        assert_eq!(
            celdas("| a \\| b | c |"),
            Some(vec!["a \\| b".into(), "c".into()])
        );
    }
}
