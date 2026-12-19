//! RUST-66 step 2 (MD-4): `relay dev_worktree reubicar` merges origin/main
//! into the request's worktree, only on conflict when the PR is registered.
//! Replaces `test_cola_reubica_por_fusion` and the git cases of
//! `test_cola_reubica_solo_conflicto`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{correr, Mundo, ID};
use serde_json::{json, Value};

/// origin/main moves with `archivo` (the delivery commits `hecho.txt`).
fn main_avanza(m: &Mundo, archivo: &str) {
    std::fs::write(m.app.join(archivo), "versión A\n").unwrap();
    correr(&m.app, "git", &["add", archivo]);
    correr(&m.app, "git", &["commit", "-q", "-m", "A"]);
    correr(&m.app, "git", &["push", "-q", "origin", "main"]);
    correr(&m.app, "git", &["fetch", "-q", "origin"]);
}

fn entregar_con_pr(m: &Mundo, pr: Option<u64>) {
    m.entregar("delivered");
    if let Some(n) = pr {
        let mut r = m.recibo();
        r["pr"] = json!(n);
        std::fs::write(m.ruta(), r.to_string()).unwrap();
    }
}

/// origin/main declares `cmd` as a quick phase of `gate_entrega`.
fn main_declara_fase(m: &Mundo, cmd: &str) {
    std::fs::create_dir_all(m.app.join(".agent-relay")).unwrap();
    std::fs::write(
        m.app.join(".agent-relay/proyecto.toml"),
        format!("gate_entrega = [{{cmd = \"{cmd}\", quick = true}}]\n"),
    )
    .unwrap();
    correr(&m.app, "git", &["add", ".agent-relay/proyecto.toml"]);
    correr(&m.app, "git", &["commit", "-q", "-m", "fase rápida"]);
    correr(&m.app, "git", &["push", "-q", "origin", "main"]);
    correr(&m.app, "git", &["fetch", "-q", "origin"]);
}

fn reubicar(m: &Mundo, modo: &[&str]) -> (i32, Value, String) {
    let mut args = vec!["reubicar", "--pedido", ID];
    args.extend_from_slice(modo);
    m.cli(&args)
}

fn rev(m: &Mundo, r: &str) -> String {
    correr(&m.dir, "git", &["rev-parse", r])
}

fn resolver(m: &Mundo) {
    std::fs::write(m.dir.join("hecho.txt"), "versión A\nx\n").unwrap();
    correr(&m.dir, "git", &["add", "hecho.txt"]);
}

/// Was `test_criterio1_entrega_original_es_primer_padre_y_ancestro` and
/// `test_criterio3_mensaje_de_la_fusion_es_el_de_linea_sincronizar`.
#[test]
fn a_resolved_conflict_keeps_the_delivery_as_first_parent() {
    let m = Mundo::nuevo();
    main_avanza(&m, "hecho.txt");
    entregar_con_pr(&m, None);
    let (code, _, err) = reubicar(&m, &[]);
    assert_eq!(code, 2);
    assert!(err.contains("conflicto al reubicar"), "{err}");
    let (code, _, err) = reubicar(&m, &[]);
    assert!(code == 2 && err.contains("reubicación en curso"), "{err}");
    let (code, _, err) = reubicar(&m, &["--continuar"]);
    assert!(
        code == 2 && err.contains("conflictos sin resolver"),
        "{err}"
    );
    resolver(&m);
    let (code, data, err) = reubicar(&m, &["--continuar"]);
    assert_eq!(code, 0, "{err}");
    let head = rev(&m, "HEAD");
    assert_eq!(data["commit"], json!(head));
    assert_eq!(rev(&m, "HEAD^1"), m.tip);
    assert_eq!(json!(rev(&m, "HEAD^2")), data["reubicada"][0]["sobre"]);
    assert!(data.get("reubicando").is_none(), "{data}");
    let asunto = correr(&m.dir, "git", &["log", "-1", "--format=%s"]);
    assert!(
        asunto.starts_with("Sincroniza dev/") && asunto.contains("con main"),
        "{asunto}"
    );
}

/// Was `test_criterio2_abortar_en_fusion_devuelve_la_entrega`.
#[test]
fn aborting_returns_the_original_delivery() {
    let m = Mundo::nuevo();
    main_avanza(&m, "hecho.txt");
    entregar_con_pr(&m, None);
    assert_eq!(reubicar(&m, &[]).0, 2);
    let (code, data, err) = reubicar(&m, &["--abortar"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(rev(&m, "HEAD"), m.tip);
    assert_eq!(data["commit"], json!(m.tip));
    assert!(data.get("reubicando").is_none(), "{data}");
    let (code, _, err) = reubicar(&m, &["--abortar"]);
    assert!(
        code == 2 && err.contains("no hay reubicación en curso"),
        "{err}"
    );
}

/// Was `test_criterio1_pr_registrada_fusion_limpia_no_reubica`.
#[test]
fn a_registered_pr_with_a_clean_merge_is_not_moved() {
    let m = Mundo::nuevo();
    main_avanza(&m, "otro.txt");
    entregar_con_pr(&m, Some(17));
    let antes = std::fs::read_to_string(m.ruta()).unwrap();
    let (code, _, err) = reubicar(&m, &[]);
    assert_eq!(code, 2);
    assert!(err.contains("no hace falta reubicar"), "{err}");
    assert_eq!(std::fs::read_to_string(m.ruta()).unwrap(), antes);
    assert_eq!(rev(&m, "HEAD"), m.tip);
}

/// Was `test_criterio2_sin_pr_reubica_como_hoy`: without a PR a clean merge
/// moves the delivery; already on top of main it is a no-op.
#[test]
fn without_a_pr_a_clean_merge_moves_the_delivery() {
    let m = Mundo::nuevo();
    main_avanza(&m, "otro.txt");
    entregar_con_pr(&m, None);
    let (code, data, err) = reubicar(&m, &[]);
    assert_eq!(code, 0, "{err}");
    assert_ne!(data["commit"], json!(m.tip));
    assert_eq!(data["reubicada"][0]["desde"], json!(m.tip));
    assert!(data.get("reubicando").is_none(), "{data}");
    assert_eq!(json!(rev(&m, "HEAD")), data["commit"]);
    let (code, otra, err) = reubicar(&m, &[]);
    assert_eq!((code, &otra["commit"]), (0, &data["commit"]), "{err}");
}

/// Was `test_criterio3_con_pr_y_conflicto_sigue_informando_conflicto`.
#[test]
fn a_registered_pr_in_conflict_is_still_moved_by_hand() {
    let m = Mundo::nuevo();
    main_avanza(&m, "hecho.txt");
    entregar_con_pr(&m, Some(17));
    let (code, _, err) = reubicar(&m, &[]);
    assert!(code == 2 && err.contains("conflicto"), "{err}");
    let r = m.recibo();
    assert_eq!(r["commit"], json!(m.tip));
    assert_eq!(r["reubicando"]["desde"], json!(m.tip));
}

/// REUBICAR-FASES-RAPIDAS: a merge whose tree leaves a quick phase red is
/// refused with the phase and its output, without registering the commit;
/// the move stays in progress and `--continuar` re-runs the check after the
/// fix.
#[test]
fn a_red_quick_phase_after_the_merge_is_not_registered() {
    let m = Mundo::nuevo();
    main_avanza(&m, "otro.txt");
    main_declara_fase(
        &m,
        "grep -q compatible hecho.txt || { echo 'hecho.txt no marca compatible'; exit 1; }",
    );
    entregar_con_pr(&m, None);
    let antes = m.recibo();
    let (code, _, err) = reubicar(&m, &[]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("[regla:fase-rapida]"), "{err}");
    assert!(err.contains("fase rápida en rojo"), "{err}");
    assert!(err.contains("hecho.txt no marca compatible"), "{err}");
    assert!(err.contains("--continuar"), "{err}");
    let despues = m.recibo();
    assert_eq!(despues["commit"], antes["commit"], "{despues}");
    assert!(despues.get("reubicada").is_none(), "{despues}");
    assert_eq!(despues["reubicando"]["desde"], json!(m.tip), "{despues}");
    assert_ne!(rev(&m, "HEAD"), m.tip, "el merge quedó en el worktree");
    std::fs::write(m.dir.join("hecho.txt"), "x\ncompatible\n").unwrap();
    correr(&m.dir, "git", &["add", "hecho.txt"]);
    correr(&m.dir, "git", &["commit", "-q", "-m", "compatible"]);
    let (code, data, err) = reubicar(&m, &["--continuar"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(json!(rev(&m, "HEAD")), data["commit"]);
    assert!(data.get("reubicando").is_none(), "{data}");
    assert_eq!(data["reubicada"][0]["desde"], json!(m.tip));
}
