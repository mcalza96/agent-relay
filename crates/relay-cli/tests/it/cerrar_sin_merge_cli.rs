//! RUST-66 step 2 (MD-4): `relay dev_worktree cerrar --pedido ID --sin-merge
//! --reporte R` closes a read-only request without a merge. Replaces
//! `test_dw_cierre::SoloLecturaTest` and the `close_sin_merge` cases of
//! `test_dw_lineas`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{con_linea, correr, Mundo, ID};
use serde_json::{json, Value};
use std::path::PathBuf;

fn gestion(m: &Mundo) -> PathBuf {
    m.root.parent().unwrap().to_path_buf()
}

/// The ticket's row in `epic-x/STATUS.md` with `lane`; no row with `None`.
fn status(m: &Mundo, lane: Option<&str>) {
    let epic = gestion(m).join("epic-x");
    std::fs::create_dir_all(&epic).unwrap();
    let fila = lane.map_or(String::new(), |l| {
        format!("| TK-1 mapeo | {l} | — | in progress | dev | — | 2026-11-17 |\n")
    });
    let tabla = format!(
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n{fila}"
    );
    std::fs::write(epic.join("STATUS.md"), tabla).unwrap();
}

fn reporte(m: &Mundo) -> String {
    let ruta = gestion(m).join("epic-x").join("TK-1-reporte.md");
    std::fs::write(&ruta, "# TK-1\n\n| archivo | fila |\n").unwrap();
    ruta.to_string_lossy().to_string()
}

/// A read-only dev leaves no commit: its branch stays at the base.
fn sin_commit(m: &Mundo) {
    let base = m.entry["base"].as_str().unwrap().to_string();
    correr(&m.dir, "git", &["reset", "-q", "--hard", &base]);
}

fn cerrar(m: &Mundo, reporte: &str) -> (i32, Value, String) {
    m.cli(&[
        "cerrar",
        "--pedido",
        ID,
        "--sin-merge",
        "--reporte",
        reporte,
    ])
}

fn vivo(m: &Mundo) -> bool {
    m.dir.exists() && m.rama()
}

/// Was `test_retira_worktree_y_rama_sin_merge_y_es_idempotente`.
#[test]
fn a_read_only_request_closes_without_a_merge_once() {
    let m = Mundo::nuevo();
    status(&m, Some("solo lectura"));
    sin_commit(&m);
    let main = correr(&m.app, "git", &["rev-parse", "main"]);
    let r = reporte(&m);
    let (code, data, err) = cerrar(&m, &r);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        (data["status"].as_str(), &data["sin_merge"]),
        (Some("closed"), &json!(true))
    );
    assert!(!m.dir.exists() && !m.rama());
    assert_eq!(correr(&m.app, "git", &["rev-parse", "main"]), main);
    let (code, otra, err) = cerrar(&m, &r);
    assert_eq!((code, &otra), (0, &data), "{err}");
    assert_eq!(m.recibo()["status"], "closed");
}

/// Was `test_sin_fila_o_con_otra_lane_falla_explicito_y_no_toca_nada`.
#[test]
fn without_one_read_only_row_it_refuses_and_touches_nothing() {
    let m = Mundo::nuevo();
    sin_commit(&m);
    for lane in [None, Some("dev"), Some("solo lectura extendida")] {
        status(&m, lane);
        let (code, _, err) = cerrar(&m, &reporte(&m));
        assert_eq!(code, 2, "{lane:?}");
        assert!(err.contains("no adivina"), "{err}");
        assert!(vivo(&m));
    }
    assert!(!m.ruta().exists());
}

/// Was `test_rama_con_cambios_o_reporte_fuera_de_gestion_no_se_cierra` and
/// `test_cli_cerrar_exige_integrado_o_sin_merge_con_reporte`.
#[test]
fn a_branch_with_commits_a_foreign_report_or_bad_flags_are_refused() {
    let m = Mundo::nuevo();
    status(&m, Some("Solo-lectura"));
    let afuera = m.app.join("reporte.md");
    std::fs::write(&afuera, "x\n").unwrap();
    let (code, _, err) = cerrar(&m, &afuera.to_string_lossy());
    assert_eq!(code, 2);
    assert!(err.contains("dentro de la carpeta de gestión"), "{err}");
    let (code, _, err) = cerrar(&m, &reporte(&m));
    assert_eq!(code, 2);
    assert!(err.contains("no deja commits"), "{err}");
    let r = reporte(&m);
    for args in [
        &["cerrar", "--pedido", ID, "--sin-merge"][..],
        &[
            "cerrar",
            "--pedido",
            ID,
            "--sin-merge",
            "--reporte",
            &r,
            "--integrado",
            "x",
        ],
    ] {
        let (code, _, err) = m.cli(args);
        assert_eq!(code, 2);
        assert!(err.contains("exige --pedido y --reporte"), "{err}");
    }
    assert!(vivo(&m) && !m.ruta().exists());
}

/// Was `test_cerrar_sin_merge_revierte_integra_y_deja_dif_limpio`.
#[test]
fn the_requests_integra_is_reverted_and_the_line_diff_is_clean() {
    let mut m = Mundo::nuevo();
    con_linea(&mut m, &[]);
    status(&m, Some("solo lectura"));
    relay_request::lineas_integra::integrar(&m.root, "x", ID, "TK-1", &m.tip).unwrap();
    let antes = correr(&m.app, "git", &["rev-parse", "pm/x"]);
    let (code, data, err) = cerrar(&m, &reporte(&m));
    assert_eq!(
        (code, data["status"].as_str()),
        (0, Some("closed")),
        "{err}"
    );
    assert_ne!(correr(&m.app, "git", &["rev-parse", "pm/x"]), antes);
    let asunto = correr(&m.app, "git", &["log", "--format=%s", "-n", "1", "pm/x"]);
    assert!(asunto.contains("Revierte integra"), "{asunto}");
    assert_eq!(correr(&m.app, "git", &["diff", "main", "pm/x"]), "");
    assert!(
        !m.dir.exists() && m.rama(),
        "a local-only tip keeps its branch"
    );
}

/// Was `test_revert_en_conflicto_aborta_linea_intacta_y_avisa`.
#[test]
fn a_revert_in_conflict_keeps_the_line_and_the_request() {
    let mut m = Mundo::nuevo();
    con_linea(&mut m, &[]);
    status(&m, Some("solo lectura"));
    relay_request::lineas_integra::integrar(&m.root, "x", ID, "TK-1", &m.tip).unwrap();
    let dir = m.root.parent().unwrap().parent().unwrap().join("linea-x");
    std::fs::write(dir.join("hecho.txt"), "otro pedido lo cambió\n").unwrap();
    correr(&dir, "git", &["commit", "-q", "-am", "otro"]);
    let antes = correr(&dir, "git", &["rev-parse", "HEAD"]);
    let (code, _, err) = cerrar(&m, &reporte(&m));
    assert_eq!(code, 2);
    assert!(
        err.contains("conflicto") && err.contains("línea intacta"),
        "{err}"
    );
    assert_eq!(correr(&dir, "git", &["rev-parse", "HEAD"]), antes);
    assert_eq!(correr(&dir, "git", &["status", "--porcelain"]), "");
    assert!(vivo(&m) && !m.ruta().exists());
}

/// Was `test_sin_linea_cerrar_y_descartar_no_tocan_la_linea`: a request
/// outside the line leaves it alone.
#[test]
fn a_request_outside_the_line_leaves_it_alone() {
    let mut m = Mundo::nuevo();
    con_linea(&mut m, &[]);
    m.entry["linea"] = Value::Null;
    std::fs::write(m.root.join(".lanzar").join("log"), format!("{}\n", m.entry)).unwrap();
    status(&m, Some("solo lectura"));
    sin_commit(&m);
    let antes = correr(&m.app, "git", &["rev-parse", "pm/x"]);
    let (code, _, err) = cerrar(&m, &reporte(&m));
    assert_eq!(code, 0, "{err}");
    assert_eq!(correr(&m.app, "git", &["rev-parse", "pm/x"]), antes);
    let linea = m.root.parent().unwrap().parent().unwrap().join("linea-x");
    assert!(linea.exists());
}
