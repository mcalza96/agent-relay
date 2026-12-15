//! Phase 1 of `registrar-pr` (`registro_pr`) and LINEA-SOLO-CODIGO
//! (`registro_linea`). Replaces the Python tests of `register.register_pr`
//! rejections and `_exigir_linea_solo_codigo`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_core::testkit::github::FalsoGitHub;
use relay_engine::lanzamiento::ubicacion;
use relay_engine::registro_linea::exigir_solo_codigo;
use relay_engine::registro_pr::{registrar, Registro, MOTIVO_SHA_REVISADO};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Mundo;

impl Entorno for Mundo {
    fn destinos(&self, _: &str, _: Option<&str>, _: Option<u64>) -> Vec<String> {
        vec!["PO".to_string()]
    }
    fn asistente(&self) -> String {
        "asistente".to_string()
    }
    fn ventana_s(&self) -> f64 {
        60.0
    }
    fn epoch(&self) -> f64 {
        1000.0
    }
    fn cuando(&self) -> String {
        "2026-12-07T12:00:00-03:00".to_string()
    }
    fn despertar(&self, _: &str) {}
}

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
    project: PathBuf,
    main: String,
    head: String,
}

fn caso(linea: Option<&str>) -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(d.path()).unwrap();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    let project = base.join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = \"{}\"\nui = false\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let main = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["checkout", "-qb", "dev/T-1"]);
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["checkout", "-q", "main"]);
    let (dir, rama) = ubicacion(&project, "T-1");
    let mut lanz = json!({"id": "T-1", "project": project, "branch": rama, "base": main,
                          "directory": dir, "gestion": gestion});
    if let Some(l) = linea {
        lanz["linea"] = json!(l);
    }
    std::fs::write(root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    let mut rec = lanz.clone();
    rec["status"] = json!("delivered");
    rec["commit"] = json!(head);
    std::fs::write(root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    Caso {
        _d: d,
        root,
        project,
        main,
        head,
    }
}

fn forja(head: &str) -> FalsoGitHub {
    forja_titulo(head, "T-1")
}

fn forja_titulo(head: &str, titulo: &str) -> FalsoGitHub {
    let pr = json!({"number": 7, "state": "open", "draft": false, "title": titulo,
        "html_url": "https://github.com/o/app/pull/7",
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": "dev/T-1", "sha": head, "repo": {"full_name": "o/app"}}});
    FalsoGitHub::default()
        .con("repo visto", Ok("o/app"))
        .con("repo view", Ok("o/app"))
        .con("api repos/o/app/pulls/7", Ok(&pr.to_string()))
        .con(
            "api repos/o/app/pulls?state=open&base=main&per_page=100",
            Ok(&json!([[pr]]).to_string()),
        )
}

fn correr(c: &Caso, sha: &str, via_linea: bool, gh: &mut FalsoGitHub) -> Result<Value, String> {
    let mut r = Registro {
        root: &c.root,
        request_id: "T-1",
        pr: 7,
        sha,
        via_linea,
        sin_rojo: None,
        candados_ok: None,
        estado_ok: None,
        firma: None,
        tool: Path::new("/no/existe"),
        cupo: Value::Null,
        git: &GitCli,
        forja: gh,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &Mundo,
    };
    registrar(&mut r)
}

#[test]
fn a_line_request_is_registered_only_through_its_line() {
    let c = caso(Some("L"));
    let mut gh = forja(&c.head);
    let e = correr(&c, &c.head, false, &mut gh).unwrap_err();
    assert!(e.contains("está en la línea L"), "{e}");
    assert!(e.contains("--linea L --pr 7"), "{e}");
}

#[test]
fn a_reviewed_sha_that_is_not_the_pr_head_is_refused() {
    let c = caso(None);
    let mut gh = forja(&c.head);
    let e = correr(&c, &c.main, false, &mut gh).unwrap_err();
    assert_eq!(e, MOTIVO_SHA_REVISADO);
    assert!(gh.cerradas.is_empty());
}

fn linea_con(c: &Caso, asunto: &str) {
    git(&c.project, &["checkout", "-qb", "pm/L", &c.main]);
    std::fs::write(c.project.join("b.txt"), asunto).unwrap();
    git(&c.project, &["add", "b.txt"]);
    git(&c.project, &["commit", "-qm", asunto]);
    git(&c.project, &["checkout", "-q", "main"]);
    std::fs::create_dir_all(c.root.join(".lineas")).unwrap();
    let ln = json!({"linea": "L", "project": c.project, "branch": "pm/L", "base": c.main});
    std::fs::write(c.root.join(".lineas/L.json"), ln.to_string()).unwrap();
}

#[test]
fn a_line_with_a_direct_commit_is_refused() {
    let c = caso(None);
    linea_con(&c, "arreglo suelto");
    let e = exigir_solo_codigo(&c.root, "L", &GitCli).unwrap_err();
    assert!(e.contains("trae un commit directo"), "{e}");
    assert!(e.contains("«arreglo suelto»"), "{e}");
    // Was `test_rechazo_de_commit_directo_recomienda_descartar_sin_revertir`.
    assert!(e.contains("linea descartar"), "{e}");
    assert!(!e.contains("revierte el commit directo"), "{e}");
}

#[test]
fn a_line_that_only_integrates_passes() {
    let c = caso(None);
    linea_con(&c, "Integra T-1 en pm/L");
    exigir_solo_codigo(&c.root, "L", &GitCli).unwrap();
}

#[test]
fn a_missing_line_is_named() {
    let c = caso(None);
    let e = exigir_solo_codigo(&c.root, "Z", &GitCli).unwrap_err();
    assert!(e.starts_with("la línea Z no existe"), "{e}");
}

/// Port of `test_registro_exige_partes`: a title that declares a part only
/// registers when the ticket has `## Partes` with two or more bullets.
fn con_ticket(c: &Caso, ticket: &str, partes: Option<&str>) {
    for archivo in [".lanzar/log", ".lanzar/T-1.delivery"] {
        let ruta = c.root.join(archivo);
        let mut v: Value =
            serde_json::from_str(std::fs::read_to_string(&ruta).unwrap().trim()).unwrap();
        v["ticket"] = json!(ticket);
        std::fs::write(&ruta, format!("{v}\n")).unwrap();
    }
    if let Some(texto) = partes {
        let dir = c.root.parent().unwrap().join("epic-x/tickets");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{ticket}.md")), texto).unwrap();
    }
}

#[test]
fn a_part_title_without_declared_parts_is_refused_before_the_gate() {
    for titulo in [
        "MOTOR-X (paso previo): puente",
        "MOTOR-X: avanza (parte 1/2)",
    ] {
        let c = caso(None);
        con_ticket(&c, "MOTOR-X", None);
        let mut gh = forja_titulo(&c.head, titulo);
        let e = correr(&c, &c.head, false, &mut gh).unwrap_err();
        for trozo in ["## Partes", "MOTOR-X", "no se corre el gate"] {
            assert!(e.contains(trozo), "{titulo}: {e}");
        }
    }
}

#[test]
fn a_part_title_with_declared_parts_passes_the_parts_check() {
    let c = caso(None);
    con_ticket(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Partes\n\n- paso previo\n- puente\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X (paso previo): puente");
    if let Err(e) = correr(&c, &c.head, false, &mut gh) {
        assert!(!e.contains("## Partes"), "{e}");
    }
}

/// MAQUINA-CONTRATO-C: ticket file plus its report (`epic-x/reports/`).
/// `None` leaves the report unwritten (the ticket still exists).
fn con_reporte(c: &Caso, ticket: &str, texto: Option<&str>) {
    con_ticket(c, ticket, Some("# ticket\n"));
    if let Some(texto) = texto {
        let dir = c.root.parent().unwrap().join("epic-x/reports");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{ticket}.md")), texto).unwrap();
    }
}

/// Turns the project's `maquina_transiciones` opt-in on (the fixture's
/// `proyecto.toml` ships without the key, i.e. off by default).
fn con_opt_in(c: &Caso) {
    let ruta = c.project.join(".agent-relay/proyecto.toml");
    let texto = std::fs::read_to_string(&ruta).unwrap();
    std::fs::write(&ruta, format!("{texto}maquina_transiciones = true\n")).unwrap();
}

#[test]
fn a_report_without_transitions_section_is_refused_before_the_gate() {
    // No report file at all.
    let c = caso(None);
    con_opt_in(&c);
    con_reporte(&c, "MOTOR-X", None);
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    let e = correr(&c, &c.head, false, &mut gh).unwrap_err();
    assert!(e.contains("falta el reporte"), "{e}");
    assert!(e.contains("## Transiciones"), "{e}");
    assert!(e.contains("no se corre el gate"), "{e}");

    // Report present, section missing.
    let c = caso(None);
    con_opt_in(&c);
    con_reporte(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Decisiones fuera del ticket\n\nNinguna.\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    let e = correr(&c, &c.head, false, &mut gh).unwrap_err();
    assert!(e.contains("no trae la sección `## Transiciones`"), "{e}");
    assert!(e.contains("no se corre el gate"), "{e}");
}

#[test]
fn a_report_with_an_unknown_transition_is_refused_before_the_gate() {
    let c = caso(None);
    con_opt_in(&c);
    con_reporte(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Transiciones\n\n- cambio -> Nope -> PrAbierta\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    let e = correr(&c, &c.head, false, &mut gh).unwrap_err();
    assert!(e.contains("no está en el catálogo"), "{e}");
    assert!(e.contains("Nope"), "{e}");
    assert!(e.contains("no se corre el gate"), "{e}");
}

#[test]
fn a_report_with_a_valid_transitions_section_registers() {
    let c = caso(None);
    con_opt_in(&c);
    con_reporte(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Transiciones\n\n- registrar-pr -> EnRevision -> PrAbierta\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    // The fixture has no `origin` remote, so registration may still stop at
    // the fetch; it must not stop at the transitions check.
    if let Err(e) = correr(&c, &c.head, false, &mut gh) {
        assert!(!e.contains("## Transiciones"), "{e}");
    }
}

#[test]
fn a_report_without_a_transitions_section_registers_when_the_project_did_not_opt_in() {
    // Key off (the fixture ships without it): the check is skipped and
    // registration proceeds past it unchecked.
    let c = caso(None);
    con_reporte(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Decisiones fuera del ticket\n\nNinguna.\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    // The fixture has no `origin` remote, so registration may still stop at
    // the fetch; it must not stop at the transitions check.
    if let Err(e) = correr(&c, &c.head, false, &mut gh) {
        assert!(!e.contains("## Transiciones"), "{e}");
    }
}

#[test]
fn a_plain_title_needs_no_parts() {
    let c = caso(None);
    con_ticket(&c, "MOTOR-X", None);
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla (main en rojo: test sin assert)");
    if let Err(e) = correr(&c, &c.head, false, &mut gh) {
        assert!(!e.contains("## Partes"), "{e}");
    }
}

// LIVIANO-SIN-RANURA: the pedido lock is per pedido — the same pedido
// twice refuses, another pedido proceeds, and the lock frees on drop.
#[test]
fn the_pedido_lock_is_per_pedido() {
    use relay_engine::registro_pr::candado_pedido;
    let root = tempfile::tempdir().unwrap();
    let primero = candado_pedido(root.path(), "NR-HOMONIMOS-A1").unwrap();
    let e = candado_pedido(root.path(), "NR-HOMONIMOS-A1").unwrap_err();
    assert!(e.contains("already in course"), "{e}");
    assert!(e.contains("NR-HOMONIMOS-A1"), "{e}");
    // Another pedido locks its own file and proceeds in parallel.
    let otro = candado_pedido(root.path(), "OTRO-1").unwrap();
    drop(otro);
    drop(primero);
    // The lock dies with its holder: the next run takes it at once.
    candado_pedido(root.path(), "NR-HOMONIMOS-A1").unwrap();
}

// LIVIANO-SIN-RANURA: a second `registrar-pr` of the same pedido exits
// before any work, naming the pedido in course.
#[test]
fn a_second_registrar_of_the_same_pedido_exits_in_course() {
    use relay_engine::registro_pr::candado_pedido;
    let c = caso(None);
    let _primero = candado_pedido(&c.root, "T-1").unwrap();
    let mut gh = forja(&c.head);
    let e = correr(&c, &c.head, false, &mut gh).unwrap_err();
    assert!(e.contains("already in course"), "{e}");
    assert!(e.contains("T-1"), "{e}");
    assert!(gh.cerradas.is_empty(), "no work happened");
}
