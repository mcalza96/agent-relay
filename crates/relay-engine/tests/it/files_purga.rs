//! La purga del lanzamiento por rutas: el lanzamiento ya no lee listas de
//! archivos.
//!
//! Un ticket sin la sección y con dependencias cerradas sale lanzable
//! (main: motivo de falta de lista), y dos tickets que antes compartían una
//! ruta salen lanzables a la vez (main: `espera a`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine::lanzables::evaluar;
use std::collections::BTreeMap;

/// Fixed `Diffs`: no git, every file effect empty (unit scope).
struct DiffsFijos;

impl relay_engine::proyeccion::Diffs for DiffsFijos {
    fn nombres(&self, _repo: &str, _rango: &str) -> Vec<String> {
        Vec::new()
    }
    fn trabajo(&self, _dir: &str) -> Vec<String> {
        Vec::new()
    }
    fn revision(&self, _repo: &str, _rev: &str) -> Option<String> {
        None
    }
    fn is_on_main(&self, _repo: &str, _sha: &str) -> bool {
        false
    }
    fn is_ancestor(&self, _repo: &str, _head: &str, _main: &str) -> bool {
        false
    }
    fn principal(&self, _repo: &str) -> Option<String> {
        None
    }
}

fn gestion_con(tickets: &[(&str, &str)], filas: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let gestion = tmp.path().join("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    std::fs::write(epic.join("STATUS.md"), filas).unwrap();
    for (id, texto) in tickets {
        std::fs::write(epic.join("tickets").join(format!("{id}.md")), texto).unwrap();
    }
    std::fs::write(gestion.join("inbox").join("PM-a.md"), "").unwrap();
    tmp
}

fn motivos_de(tmp: &tempfile::TempDir) -> BTreeMap<String, Option<String>> {
    let gestion = tmp.path().join("gestion");
    let memo = tmp.path().join("memo");
    std::fs::create_dir_all(&memo).unwrap();
    let entrada = relay_engine::proyeccion::Entrada {
        gestion: &gestion,
        casa: None,
        ahora_min: None,
        ahora_epoch: None,
        memo_dir: &memo,
        registros_linea: None,
        estados: None,
    };
    evaluar(&relay_engine::proyeccion::leer(&entrada, &DiffsFijos))
        .into_iter()
        .map(|f| (f.ticket, f.motivo))
        .collect()
}

const FILA_T1: &str = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
     |---|---|---|---|---|---|---|\n\
     | T-1 | pm/a |  | pending |  |  |  |\n";

#[test]
fn ticket_sin_files_con_dependencias_cerradas_sale_lanzable() {
    let tmp = gestion_con(&[("T-1", "# T-1\n\nclase: mejora\n")], FILA_T1);
    let motivos = motivos_de(&tmp);
    assert_eq!(
        motivos.get("T-1").and_then(|m| m.clone()),
        None,
        "sin lista, sin deps abiertas: lanzable"
    );
}

#[test]
fn dos_tickets_que_compartian_ruta_salen_lanzables_a_la_vez() {
    let filas = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | T-1 | pm/a |  | pending |  |  |  |\n\
         | T-2 | pm/a |  | pending |  |  |  |\n";
    let tmp = gestion_con(
        &[
            ("T-1", "# T-1\n\n## Files\n\n- `src/comun.py`\n"),
            ("T-2", "# T-2\n\n## Files\n\n- `src/comun.py`\n"),
        ],
        filas,
    );
    let motivos = motivos_de(&tmp);
    assert_eq!(
        motivos.get("T-1").and_then(|m| m.clone()),
        None,
        "la ruta compartida ya no frena a T-1"
    );
    assert_eq!(
        motivos.get("T-2").and_then(|m| m.clone()),
        None,
        "la ruta compartida ya no frena a T-2"
    );
}
