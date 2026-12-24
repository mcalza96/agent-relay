//! Phase 1 of `registrar-pr` (`registro_pr`). Replaces the Python tests of
//! `register.register_pr` rejections.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::testkit::EntornoFalso;
use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::Repo;
use relay_engine_base::lanzamiento::ubicacion;
use relay_engine_motor::registro_pr::{registrar, Registro, MOTIVO_SHA_REVISADO};
use relay_engine_servicio::checks_registro::CHECK_DIFF_CONOCIDO;
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Caso {
    _repo: Repo,
    root: PathBuf,
    project: PathBuf,
    main: String,
    head: String,
}

fn caso() -> Caso {
    let mut repo = Repo::new().unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    repo.write(
        ".agent-relay/proyecto.toml",
        &format!("gestion = '{}'\nui = false\n", gestion.display()),
    )
    .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    repo.commit("base").unwrap();
    let main = repo.head().to_string();
    repo.git(&["checkout", "-qb", "dev/T-1"]).unwrap();
    repo.write("a.txt", "dos\n").unwrap();
    repo.commit("pr").unwrap();
    let head = repo.head().to_string();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    let (dir, rama) = ubicacion(&project, "T-1");
    let lanz = json!({"id": "T-1", "project": project, "branch": rama, "base": main,
                      "directory": dir, "gestion": gestion});
    std::fs::write(root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    let mut rec = lanz.clone();
    rec["status"] = json!("delivered");
    rec["commit"] = json!(head);
    std::fs::write(root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    Caso {
        _repo: repo,
        root,
        project,
        main,
        head,
    }
}

fn forja(head: &str) -> FakeGitHub {
    forja_titulo(head, "T-1")
}

fn forja_titulo(head: &str, titulo: &str) -> FakeGitHub {
    let pr = json!({"number": 7, "state": "open", "draft": false, "title": titulo,
        "html_url": "https://github.com/o/app/pull/7",
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": "dev/T-1", "sha": head, "repo": {"full_name": "o/app"}}});
    FakeGitHub::default()
        .with("repo visto", Ok("o/app"))
        .with("repo view", Ok("o/app"))
        .with("api repos/o/app/pulls/7", Ok(&pr.to_string()))
        .with(
            "api repos/o/app/pulls?state=open&base=main&per_page=100",
            Ok(&json!([[pr]]).to_string()),
        )
}

fn correr(c: &Caso, sha: &str, gh: &mut dyn relay_core::GitHub) -> Result<Value, String> {
    let mut r = Registro {
        root: &c.root,
        request_id: "T-1",
        pr: 7,
        sha,
        sin_rojo: None,
        candados_ok: None,
        firma: None,
        cupo: Value::Null,
        // Injected: no test reads the host disk (GATE-DISCO-AISLADO); the
        // checks under test must run even on a machine under the floor.
        disco: relay_gate::tree::Disco::Fija {
            libre_gb: f64::INFINITY,
            min_gb: 0.0,
        },
        git: &GitCli,
        forja: gh,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &entorno(),
    };
    registrar(&mut r)
}

#[test]
fn a_reviewed_sha_that_is_not_the_pr_head_is_refused() {
    let c = caso();
    let mut gh = forja(&c.head);
    let e = correr(&c, &c.main, &mut gh).unwrap_err();
    assert_eq!(e, MOTIVO_SHA_REVISADO);
    assert!(gh.closed.is_empty());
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
        let c = caso();
        con_ticket(&c, "MOTOR-X", None);
        let mut gh = forja_titulo(&c.head, titulo);
        let e = correr(&c, &c.head, &mut gh).unwrap_err();
        for trozo in ["## Partes", "MOTOR-X", "no se corre el gate"] {
            assert!(e.contains(trozo), "{titulo}: {e}");
        }
    }
}

#[test]
fn a_part_title_with_declared_parts_passes_the_parts_check() {
    let c = caso();
    con_ticket(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Partes\n\n- paso previo\n- puente\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X (paso previo): puente");
    if let Err(e) = correr(&c, &c.head, &mut gh) {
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

/// REPORTE-SECCIONES-GENERADAS: a new commit touching the declared
/// state-machine file, so the PR diff demands `## Transiciones` again
/// (without it, opting in alone no longer demands the section).
fn con_commit_maquina(c: &mut Caso) {
    c._repo
        .write(
            "docs/MAQUINA.md",
            "# MAQUINA - order state-machine contract\n\n| state | Lanzado | ARevision |\n| --- | --- | --- |\n| Alta | x | - |\n| Entregado | - | x |\n| EnRevision | - | x |\n",
        )
        .unwrap();
    c._repo.commit("maquina").unwrap();
    c.head = c._repo.head().to_string();
    let ruta = c.root.join(".lanzar/T-1.delivery");
    let mut rec: Value = serde_json::from_str(&std::fs::read_to_string(&ruta).unwrap()).unwrap();
    rec["commit"] = json!(c.head);
    std::fs::write(&ruta, rec.to_string()).unwrap();
}

#[test]
fn a_report_without_transitions_section_is_refused_before_the_gate() {
    // No report file at all.
    let mut c = caso();
    con_opt_in(&c);
    con_commit_maquina(&mut c);
    con_reporte(&c, "MOTOR-X", None);
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    let e = correr(&c, &c.head, &mut gh).unwrap_err();
    assert!(e.contains("falta el reporte"), "{e}");
    assert!(e.contains("## Transiciones"), "{e}");
    assert!(e.contains("no se corre el gate"), "{e}");

    // Report present, section missing.
    let mut c = caso();
    con_opt_in(&c);
    con_commit_maquina(&mut c);
    con_reporte(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Decisiones fuera del ticket\n\nNinguna.\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    let e = correr(&c, &c.head, &mut gh).unwrap_err();
    assert!(e.contains("no trae la sección `## Transiciones`"), "{e}");
    assert!(e.contains("no se corre el gate"), "{e}");
}

#[test]
fn a_report_with_an_unknown_transition_is_refused_before_the_gate() {
    let mut c = caso();
    con_opt_in(&c);
    con_commit_maquina(&mut c);
    con_reporte(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Transiciones\n\n- cambio -> Nope -> PrAbierta\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    let e = correr(&c, &c.head, &mut gh).unwrap_err();
    assert!(e.contains("no está en el catálogo"), "{e}");
    assert!(e.contains("Nope"), "{e}");
    assert!(e.contains("no se corre el gate"), "{e}");
}

#[test]
fn a_report_with_a_valid_transitions_section_registers() {
    let c = caso();
    con_opt_in(&c);
    con_reporte(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Transiciones\n\n- registrar-pr -> EnRevision -> PrAbierta\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    // The fixture's origin has no PR ref, so registration may still stop at
    // the fetch; it must not stop at the transitions check.
    if let Err(e) = correr(&c, &c.head, &mut gh) {
        assert!(!e.contains("## Transiciones"), "{e}");
    }
}

#[test]
fn a_report_without_a_transitions_section_registers_when_the_project_did_not_opt_in() {
    // Key off (the fixture ships without it): the check is skipped and
    // registration proceeds past it unchecked.
    let c = caso();
    con_reporte(
        &c,
        "MOTOR-X",
        Some("# MOTOR-X\n\n## Decisiones fuera del ticket\n\nNinguna.\n"),
    );
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla");
    // The fixture's origin has no PR ref, so registration may still stop at
    // the fetch; it must not stop at the transitions check.
    if let Err(e) = correr(&c, &c.head, &mut gh) {
        assert!(!e.contains("## Transiciones"), "{e}");
    }
}

#[test]
fn a_plain_title_needs_no_parts() {
    let c = caso();
    con_ticket(&c, "MOTOR-X", None);
    let mut gh = forja_titulo(&c.head, "MOTOR-X: arregla (main en rojo: test sin assert)");
    if let Err(e) = correr(&c, &c.head, &mut gh) {
        assert!(!e.contains("## Partes"), "{e}");
    }
}

// LIVIANO-SIN-RANURA: the pedido lock is per pedido — the same pedido
// twice refuses, another pedido proceeds, and the lock frees on drop.
#[test]
fn the_pedido_lock_is_per_pedido() {
    use relay_engine_motor::registro_pr::pedido_lock;
    let root = tempfile::tempdir().unwrap();
    let primero = pedido_lock(root.path(), "NR-HOMONIMOS-A1").unwrap();
    let e = pedido_lock(root.path(), "NR-HOMONIMOS-A1").unwrap_err();
    assert!(e.contains("already in course"), "{e}");
    assert!(e.contains("NR-HOMONIMOS-A1"), "{e}");
    // Another pedido locks its own file and proceeds in parallel.
    let otro = pedido_lock(root.path(), "OTRO-1").unwrap();
    drop(otro);
    drop(primero);
    // The lock dies with its holder: the next run takes it at once.
    pedido_lock(root.path(), "NR-HOMONIMOS-A1").unwrap();
}

// LIVIANO-SIN-RANURA: a second `registrar-pr` of the same pedido exits
// before any work, naming the pedido in course.
#[test]
fn a_second_registrar_of_the_same_pedido_exits_in_course() {
    use relay_engine_motor::registro_pr::pedido_lock;
    let c = caso();
    let _primero = pedido_lock(&c.root, "T-1").unwrap();
    let mut gh = forja(&c.head);
    let e = correr(&c, &c.head, &mut gh).unwrap_err();
    assert!(e.contains("already in course"), "{e}");
    assert!(e.contains("T-1"), "{e}");
    assert!(gh.closed.is_empty(), "no work happened");
}

fn entorno() -> EntornoFalso {
    EntornoFalso {
        destinos: vec!["PO".to_string()],
        ..EntornoFalso::default()
    }
}

/// The branch's head on `origin`, as the forge would serve it.
fn head_remoto(project: &Path, rama: &str) -> String {
    relay_core::testkit::repo::git::run(
        project,
        &["ls-remote", "origin", &format!("refs/heads/{rama}")],
    )
    .split_whitespace()
    .next()
    .unwrap_or_default()
    .to_string()
}

/// Forge double that answers the PR identity with the branch's real head on
/// `origin`: after `registrar-pr` pushes, the next read sees the pushed
/// commit, exactly like the real forge.
struct ForjaViva {
    base: FakeGitHub,
    project: PathBuf,
    rama: String,
}

impl ForjaViva {
    fn pr(&self) -> String {
        json!({"number": 7, "state": "open", "draft": false, "title": "T-1",
            "html_url": "https://github.com/o/app/pull/7",
            "base": {"ref": "main", "repo": {"full_name": "o/app"}},
            "head": {"ref": self.rama, "sha": head_remoto(&self.project, &self.rama),
                     "repo": {"full_name": "o/app"}}})
        .to_string()
    }
}

impl relay_core::GitHub for ForjaViva {
    fn repo_visto(&self, repo: &str) -> Result<String, String> {
        self.base.repo_visto(repo)
    }
    fn nombre_forja(&self, repo: &str) -> Result<String, String> {
        self.base.nombre_forja(repo)
    }
    fn api(&self, _repo: &str, ruta: &str) -> Result<String, String> {
        if ruta == "repos/o/app/pulls/7" {
            return Ok(self.pr());
        }
        self.base.api(_repo, ruta)
    }
    fn pr_view(&self, repo: &str, number: u64) -> Result<String, String> {
        self.base.pr_view(repo, number)
    }
    fn crear_pr(
        &mut self,
        repo: &str,
        base: &str,
        head: &str,
        titulo: &str,
        cuerpo: &str,
    ) -> Result<u64, String> {
        self.base.crear_pr(repo, base, head, titulo, cuerpo)
    }
    fn cerrar_pr(&mut self, repo: &str, numero: u64, comentario: &str) -> Result<(), String> {
        self.base.cerrar_pr(repo, numero, comentario)
    }
    fn comentar(&self, repo: &str, numero: u64, texto: &str) -> Result<(), String> {
        self.base.comentar(repo, numero, texto)
    }
}

/// HEAD-UN-DUENO (D4) criterion 1: a retry that reuses the PR registers its
/// new commit with no manual push: `registrar-pr` pushes through
/// `empujar_rama` and no longer answers `MOTIVO_SHA_REVISADO`.
#[test]
fn a_retry_reusing_the_pr_registers_without_a_manual_push() {
    let c = caso();
    let git = relay_core::testkit::repo::git::run;
    git(&c.project, &["checkout", "-q", "dev/T-1"]);
    std::fs::write(c.project.join("a.txt"), "tres\n").unwrap();
    git(&c.project, &["commit", "-qam", "corrección"]);
    let nuevo = git(&c.project, &["rev-parse", "HEAD"]);
    git(&c.project, &["checkout", "-q", "main"]);
    git(
        &c.project,
        &[
            "push",
            "-q",
            "origin",
            &format!("{}:refs/heads/dev/T-1", c.head),
        ],
    );
    let mut forja = ForjaViva {
        base: forja_titulo(&c.head, "T-1"),
        project: c.project.clone(),
        rama: "dev/T-1".to_string(),
    };
    match correr(&c, &nuevo, &mut forja) {
        Ok(_) => {}
        Err(e) => assert!(!e.contains(MOTIVO_SHA_REVISADO), "{e}"),
    }
    assert_eq!(
        head_remoto(&c.project, "dev/T-1"),
        nuevo,
        "la rama de la PR quedó en el commit registrado, sin push a mano"
    );
}

/// Forge double that counts every `api` route it is asked for.
struct ForjaContadora {
    base: FakeGitHub,
    rutas: std::cell::RefCell<Vec<String>>,
}

impl relay_core::GitHub for ForjaContadora {
    fn repo_visto(&self, repo: &str) -> Result<String, String> {
        self.base.repo_visto(repo)
    }
    fn nombre_forja(&self, repo: &str) -> Result<String, String> {
        self.base.nombre_forja(repo)
    }
    fn api(&self, repo: &str, ruta: &str) -> Result<String, String> {
        self.rutas.borrow_mut().push(ruta.to_string());
        self.base.api(repo, ruta)
    }
    fn pr_view(&self, repo: &str, number: u64) -> Result<String, String> {
        self.base.pr_view(repo, number)
    }
    fn crear_pr(
        &mut self,
        repo: &str,
        base: &str,
        head: &str,
        titulo: &str,
        cuerpo: &str,
    ) -> Result<u64, String> {
        self.base.crear_pr(repo, base, head, titulo, cuerpo)
    }
    fn cerrar_pr(&mut self, repo: &str, numero: u64, comentario: &str) -> Result<(), String> {
        self.base.cerrar_pr(repo, numero, comentario)
    }
    fn comentar(&self, repo: &str, numero: u64, texto: &str) -> Result<(), String> {
        self.base.comentar(repo, numero, texto)
    }
}

/// Point 4: the registration photo reads `pulls/7` once; the only other
/// read is the kept re-read after the tree checks (the head may have
/// moved meanwhile), for exactly two reads in a clean registration.
#[test]
fn registration_reads_the_pr_twice_only_for_the_final_reread() {
    let c = caso();
    let mut gh = ForjaContadora {
        base: forja(&c.head),
        rutas: std::cell::RefCell::new(Vec::new()),
    };
    let r = correr(&c, &c.head, &mut gh);
    assert!(r.is_ok(), "{r:?}");
    let rutas = gh.rutas.borrow();
    let lecturas = rutas
        .iter()
        .filter(|ruta| *ruta == "repos/o/app/pulls/7")
        .count();
    assert_eq!(lecturas, 2, "lecturas de pulls/7: {rutas:?}");
    assert!(
        rutas
            .iter()
            .any(|ruta| ruta == "repos/o/app/pulls?state=open&base=main&per_page=100"),
        "el listado de abiertas sigue una vez: {rutas:?}"
    );
}

/// Declares `checks` in the fixture's head (committed on the PR branch,
/// receipt moved to the new head), like `con_commit_maquina`.
fn con_checks(c: &mut Caso, checks: &str) {
    let git = relay_core::testkit::repo::git::run;
    git(&c.project, &["checkout", "-q", "dev/T-1"]);
    let ruta = c.project.join(".agent-relay/proyecto.toml");
    let texto = std::fs::read_to_string(&ruta).unwrap();
    std::fs::write(&ruta, format!("{texto}checks_registro = [{checks}]\n")).unwrap();
    git(&c.project, &["commit", "-qam", "checks"]);
    c.head = git(&c.project, &["rev-parse", "HEAD"]);
    git(&c.project, &["checkout", "-q", "main"]);
    let rec = c.root.join(".lanzar/T-1.delivery");
    let mut v: Value = serde_json::from_str(std::fs::read_to_string(&rec).unwrap().trim()).unwrap();
    v["commit"] = json!(c.head);
    std::fs::write(&rec, format!("{v}\n")).unwrap();
}

/// The ticket report `entregar` would leave: delivered SHA line plus
/// the mcview diff section (body or fail-open line).
fn reporte_con_diff(c: &Caso, cuerpo: &str) {
    con_reporte(
        c,
        "MOTOR-X",
        Some(&format!(
            "# MOTOR-X\n\n**SHA entregado:** `{}`\n\n## Diff contra main\n\n{}\n\n## Criterios\n\n",
            &c.head[..12],
            cuerpo
        )),
    );
}

/// Runs `registrar` with a fake `mcview` first on `PATH`: touching
/// `marca` is how the test tells the exact known check ran (its
/// `|| true` swallows every failure, leaving no other trace).
fn correr_con_mcview_falso(
    c: &Caso,
    marca: &Path,
    gh: &mut dyn relay_core::GitHub,
) -> Result<Value, String> {
    let dir = tempfile::tempdir().unwrap();
    let marca_sh = marca.display().to_string().replace('\\', "/");
    let sh = format!("#!/bin/sh\ntouch \"{marca_sh}\"\necho '{{\"huerfanos_nuevos\":[]}}'\n");
    let cmd = format!(
        "@echo off\r\necho. > \"{}\"\r\necho {{\"huerfanos_nuevos\":[]}}\r\n",
        marca.display()
    );
    relay_core::testkit::bin::write_double(dir.path(), "mcview", &sh, &cmd);
    #[cfg(windows)]
    {
        std::fs::write(dir.path().join("mcview"), &sh).unwrap();
        relay_core::fs::make_executable(&dir.path().join("mcview")).unwrap();
    }
    let viejo = std::env::var_os("PATH");
    std::env::set_var(
        "PATH",
        relay_core::testkit::bin::path_prepending(dir.path()),
    );
    let resultado = correr(c, &c.head, gh);
    match viejo {
        Some(valor) => std::env::set_var("PATH", valor),
        None => std::env::remove_var("PATH"),
    }
    resultado
}

/// Points 2-3: with the delivery's diff over this same tree in the
/// report — `DIFF vs <base>` matching the recomputed work base and the
/// orphan block present — the mcview check does not run again, and
/// the preserved marks are its warning datum; absent, fail-open,
/// another tree's, another base's, or no orphan datum lets it run.
#[test]
fn previo_de_entrega_evita_repetir_el_diff_mcview() {
    let marca = |c: &Caso| c.root.join("corrio-check");
    let con_check_exacta = |c: &mut Caso| {
        con_checks(c, &format!("'{CHECK_DIFF_CONOCIDO}'"));
    };
    let bloque = "HUERFANOS-REGISTRO: 1\n- sintetico (crates/ficticio/src/modulo.rs)";
    // The work base the section must name: registrar recomputes it
    // against `origin/main`, which in this fixture is not local `main`.
    let base_del_diff = |c: &Caso| {
        relay_core::testkit::repo::git::run(&c.project, &["merge-base", "origin/main", &c.head])
    };

    // Mismo árbol, base de la sección correcta y marca preservada:
    // no corre, registra igual.
    let mut c = caso();
    con_check_exacta(&mut c);
    reporte_con_diff(&c, &format!("DIFF vs {}\n{bloque}", base_del_diff(&c)));
    let mut gh = forja(&c.head);
    let r = correr_con_mcview_falso(&c, &marca(&c), &mut gh);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        r.unwrap().get("pr").and_then(Value::as_u64),
        Some(7),
        "el registro queda igual"
    );
    assert!(!marca(&c).exists(), "el diff no vuelve a correr");

    // Reporte ausente: corre.
    let mut c = caso();
    con_check_exacta(&mut c);
    con_reporte(&c, "MOTOR-X", None);
    let mut gh = forja(&c.head);
    let r = correr_con_mcview_falso(&c, &marca(&c), &mut gh);
    assert!(r.is_ok(), "sin resultado: el control corre: {r:?}");
    assert!(marca(&c).exists(), "sin resultado: el control corre");

    // Sección fail-open (resultado rojo/ilegible): corre.
    let mut c = caso();
    con_check_exacta(&mut c);
    reporte_con_diff(&c, "Diff no revisado: motivo=vacio");
    let mut gh = forja(&c.head);
    assert!(correr_con_mcview_falso(&c, &marca(&c), &mut gh).is_ok());
    assert!(marca(&c).exists(), "diff no revisado: el control corre");

    // Reporte de otro árbol: corre.
    let mut c = caso();
    con_check_exacta(&mut c);
    con_reporte(
        &c,
        "MOTOR-X",
        Some(&format!(
            "# MOTOR-X\n\n**SHA entregado:** `{}`\n\n## Diff contra main\n\nDIFF vs {}\n{bloque}\n",
            &c.main[..12],
            c.main
        )),
    );
    let mut gh = forja(&c.head);
    assert!(correr_con_mcview_falso(&c, &marca(&c), &mut gh).is_ok());
    assert!(marca(&c).exists(), "otro árbol: el control corre");

    // Sin el dato de huérfanos en la sección: corre.
    let mut c = caso();
    con_check_exacta(&mut c);
    reporte_con_diff(
        &c,
        &format!("DIFF vs {}\ncuerpo sin el bloque", base_del_diff(&c)),
    );
    let mut gh = forja(&c.head);
    assert!(correr_con_mcview_falso(&c, &marca(&c), &mut gh).is_ok());
    assert!(
        marca(&c).exists(),
        "sin el dato de huérfanos: el control corre"
    );

    // La sección nombra otra base que la recalculada: corre.
    let mut c = caso();
    con_check_exacta(&mut c);
    reporte_con_diff(&c, &format!("DIFF vs {}\nHUERFANOS-REGISTRO: 0", c.head));
    let mut gh = forja(&c.head);
    assert!(correr_con_mcview_falso(&c, &marca(&c), &mut gh).is_ok());
    assert!(
        marca(&c).exists(),
        "base de la sección distinta: el control corre"
    );

    // Sin la línea DIFF vs inicial: corre.
    let mut c = caso();
    con_check_exacta(&mut c);
    reporte_con_diff(&c, "HUERFANOS-REGISTRO: 0");
    let mut gh = forja(&c.head);
    assert!(correr_con_mcview_falso(&c, &marca(&c), &mut gh).is_ok());
    assert!(marca(&c).exists(), "sin línea DIFF vs: el control corre");
}
