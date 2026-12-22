//! RUST-60: delivery content rules over scripted git and a temp gestion.
//!
//! Replace the Python tests of `_sin_copias_de_gestion`, `_reporte_cita` and
//! `_files_vs_decisiones` (copia por hash, merge-base, glob, long decisions).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine::delivery_check::{
    changed, completar_reporte, crear_reporte_si_falta, criterios, no_gestion_copies, plantilla,
    plantilla_en_lanzamiento, puntos_del_ticket, report_cites, rules, Delivery,
};
use relay_git::arbol::FalsoGit;
use std::path::Path;

/// Serializes the process-wide `HOME` swap below: tests of one binary run
/// in parallel threads sharing one environment.
static HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Isolated `HOME` with a single slot, installed as the process `HOME` for
/// the test: no test may take the real machine slot. Restores the previous
/// `HOME` on drop; holds the shared lock so parallel tests of this binary
/// do not race on the process environment.
struct IsolatedHome {
    _lock: std::sync::MutexGuard<'static, ()>,
    _home: tempfile::TempDir,
    previous: Option<std::ffi::OsString>,
}

fn isolated_home_with_one_slot() -> IsolatedHome {
    let lock = HOME_LOCK.lock().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".agent-relay")).unwrap();
    std::fs::write(
        home.path().join(".agent-relay/config.toml"),
        "[resources]\nheavy_slots = 1\n",
    )
    .unwrap();
    let previous = std::env::var_os("HOME");
    // The static lock above serializes every process-env mutation
    // of `HOME` in this test binary.
    std::env::set_var("HOME", home.path());
    IsolatedHome {
        _lock: lock,
        _home: home,
        previous,
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        // The guard still holds the lock (field drop order runs
        // this before the fields).
        match self.previous.take() {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
    }
}

const SHA: &str = "abcdef1234567890abcdef1234567890abcdef12";

fn gestion(report: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tmp: {e}"));
    let epic = dir.path().join("epic-x");
    let write = |rel: &str, text: &str| {
        let path = epic.join(rel);
        std::fs::create_dir_all(path.parent().unwrap_or(&epic))
            .unwrap_or_else(|e| panic!("mkdir: {e}"));
        std::fs::write(path, text).unwrap_or_else(|e| panic!("write: {e}"));
    };
    write("tickets/T-1.md", "# T-1\n");
    if let Some(text) = report {
        write("reports/T-1.md", text);
    }
    dir
}

fn delivery(gestion: &Path) -> Delivery<'_> {
    Delivery {
        project: Path::new("/repo"),
        gestion,
        base: "base",
        sha: SHA,
        ticket: Some("T-1"),
    }
}

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn a_report_without_sha_or_decisions_is_refused() {
    let g = gestion(Some("SHA abcdef12\n"));
    let git = FalsoGit::default();
    let err = report_cites(&git, &delivery(g.path()))
        .err()
        .unwrap_or_default();
    assert!(err.contains("## Decisiones fuera del ticket"), "{err}");
    let g = gestion(Some("## Decisiones fuera del ticket\nNinguna\n"));
    let err = report_cites(&git, &delivery(g.path()))
        .err()
        .unwrap_or_default();
    assert!(err.contains("no cita el SHA entregado abcdef12"), "{err}");
    let g = gestion(None);
    let err = report_cites(&git, &delivery(g.path()))
        .err()
        .unwrap_or_default();
    assert!(err.contains("falta el reporte"), "{err}");
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nNinguna\n"));
    assert_eq!(report_cites(&git, &delivery(g.path())), Ok(()));
}

fn problems_mention(report: &str, seccion: &str) -> bool {
    relay_gate::cola::report_problems(Some(report), "r.md", None, true, None)
        .iter()
        .any(|p| p.contains(&format!("`## {seccion}`")))
}

// REPORTE-SIN-PLANTILLA: la plantilla recién creada da un problema por
// sección; una rellena, ninguno.
#[test]
fn plantilla_recien_creada_da_un_problema_por_seccion() {
    use relay_gate::cola::{report_problems, MARCADORES_PLANTILLA};
    let corto = "abcdef12";
    // REPORTE-SECCIONES-GENERADAS: la sección `## Transiciones` solo va en
    // la plantilla cuando el diff toca la máquina (`docs/MAQUINA.md`).
    let archivos = vec![
        "crates/a/src/lib.rs".to_string(),
        "docs/MAQUINA.md".to_string(),
    ];
    let fresca = relay_engine::delivery_check::plantilla("T-1", corto, &archivos);
    assert!(fresca.contains(corto), "{fresca}");
    // BUROCRACIA-DEV: the evidence is generated from the diff, not asked.
    assert!(fresca.contains("`crates/a/src/lib.rs`"), "{fresca}");
    assert!(!problems_mention(&fresca, "Evidencia"), "{fresca}");
    let problems = report_problems(Some(&fresca), "reports/T-1.md", Some(corto), true, None);
    assert_eq!(problems.len(), MARCADORES_PLANTILLA.len(), "{problems:?}");
    for (seccion, _) in MARCADORES_PLANTILLA {
        assert!(problems.iter().any(|p| p.contains(seccion)), "{problems:?}");
    }
    let mut rellena = fresca;
    for (_, marcador) in MARCADORES_PLANTILLA {
        rellena = rellena.replace(marcador, "contenido real");
    }
    assert_eq!(
        report_problems(Some(&rellena), "reports/T-1.md", Some(corto), true, None),
        Vec::<String>::new()
    );
}

// ENTREGA-REPORTE-DE-UNA: one `--revisar` lists every report problem, so a
// report without SHA and without `## Transiciones` names both at once.
#[test]
fn report_cites_lists_every_problem_at_once() {
    let proj = tempfile::tempdir().unwrap_or_else(|e| panic!("tmp: {e}"));
    let conf = proj.path().join(".agent-relay");
    std::fs::create_dir_all(&conf).unwrap_or_else(|e| panic!("mkdir: {e}"));
    std::fs::write(conf.join("proyecto.toml"), "maquina_transiciones = true\n")
        .unwrap_or_else(|e| panic!("write: {e}"));
    let g = gestion(Some("# T-1\n\n## Decisiones fuera del ticket\nNinguna.\n"));
    let d = Delivery {
        project: proj.path(),
        gestion: g.path(),
        base: "base",
        sha: SHA,
        ticket: Some("T-1"),
    };
    let err = report_cites(&FalsoGit::default(), &d)
        .err()
        .unwrap_or_default();
    assert!(err.contains("no cita el SHA entregado abcdef12"), "{err}");
    assert!(err.contains("## Transiciones"), "{err}");
    assert_eq!(err.lines().count(), 2, "{err}");
}

// ENTREGAR-UNA-PASADA (rework ronda 1): the launcher cannot know the
// delivered SHA or the diff, so its template carries pending markers —
// never the base SHA and never a generated evidence over an empty diff.
// At delivery `completar_reporte` replaces both in place (no appended
// duplicate), heals a report an old launcher created with the base, and
// leaves a dev-written report with the old append-only behavior.
#[test]
fn launch_pending_report_is_completed_in_place_not_appended() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tmp: {e}"));
    let ruta = dir.path().join("T-1.md");
    let corto = "abcdef12";
    let archivos = paths(&["src/a.rs", "src/b.rs"]);
    std::fs::write(&ruta, plantilla_en_lanzamiento("T-1")).unwrap_or_else(|e| panic!("{e}"));
    completar_reporte(&ruta, corto, &archivos);
    let completo = std::fs::read_to_string(&ruta).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        completo.matches("**SHA entregado:**").count(),
        1,
        "{completo}"
    );
    assert!(
        completo.contains(&format!("**SHA entregado:** `{corto}`")),
        "{completo}"
    );
    assert!(completo.contains("sobre `abcdef12`"), "{completo}");
    assert!(completo.contains("- `src/a.rs`"), "{completo}");
    assert!(!completo.contains("pendiente"), "{completo}");
    assert!(
        !completo.contains("(el diff no cambia archivos)"),
        "{completo}"
    );
    assert!(
        !completo
            .trim_end()
            .ends_with(&format!("**SHA entregado:** `{corto}`")),
        "{completo}"
    );
    // Legacy: a report the old launcher created citing the base SHA with
    // an empty diff list, plus the duplicate line the old append added.
    let legado = format!(
        "{}\n**SHA entregado:** `{corto}`\n",
        plantilla("T-1", "99999999", &[])
    );
    std::fs::write(&ruta, legado).unwrap_or_else(|e| panic!("{e}"));
    completar_reporte(&ruta, corto, &archivos);
    let sanado = std::fs::read_to_string(&ruta).unwrap_or_else(|e| panic!("{e}"));
    assert!(!sanado.contains("99999999"), "{sanado}");
    assert_eq!(sanado.matches("**SHA entregado:**").count(), 1, "{sanado}");
    assert!(sanado.contains("- `src/b.rs`"), "{sanado}");
    assert!(!sanado.contains("(el diff no cambia archivos)"), "{sanado}");
    // A dev-written report without generated lines: append only, as before.
    std::fs::write(&ruta, "contenido previo sin sha\n").unwrap_or_else(|e| panic!("{e}"));
    completar_reporte(&ruta, corto, &archivos);
    assert_eq!(
        std::fs::read_to_string(&ruta).unwrap_or_else(|e| panic!("{e}")),
        format!("contenido previo sin sha\n\n**SHA entregado:** `{corto}`\n")
    );
}

// Paths outside the ticket's scope never block delivery: the decisions
// section is the only scope record (FILES-PURGA).
#[test]
fn paths_outside_the_decisions_section_never_block() {
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nNinguna\n"));
    let git = FalsoGit::default().con(
        &format!("diff --name-only origin/main...{SHA}"),
        Ok("src/a.py\nsrc/z.py"),
    );
    assert_eq!(rules(&git, &delivery(g.path())), Vec::<String>::new());
}

#[test]
fn the_diff_is_three_dots_over_main_else_the_base() {
    let g = gestion(None);
    let d = delivery(g.path());
    let git = FalsoGit::default().con(
        &format!("diff --name-only origin/main...{SHA}"),
        Ok("own.py\n"),
    );
    assert_eq!(
        changed(&git, &d),
        paths(&["own.py"]),
        "what came from main does not count"
    );
    let git = FalsoGit::default().con(
        &format!("diff --name-only base {SHA}"),
        Ok("entrado-0\nown.py"),
    );
    assert_eq!(
        changed(&git, &d),
        paths(&["entrado-0", "own.py"]),
        "without a merge-base, the request base"
    );
}

#[test]
fn a_copy_is_the_same_path_with_the_same_blob() {
    let g = gestion(None);
    std::fs::write(g.path().join("notes.md"), "x").unwrap_or_else(|e| panic!("write: {e}"));
    let real = relay_core::fs::canonical(g.path()).unwrap_or_else(|_| g.path().to_path_buf());
    let local = format!("hash-object {}", real.join("notes.md").display());
    let d = delivery(g.path());
    let changed = paths(&["notes.md", "src/a.py"]);
    let same = FalsoGit::default()
        .con(
            &format!("ls-tree --object-only {SHA} -- notes.md"),
            Ok("blob1"),
        )
        .con(&local, Ok("blob1"));
    let err = no_gestion_copies(&same, &d, &changed)
        .err()
        .unwrap_or_default();
    assert!(
        err.contains("copias de archivos de gestión: notes.md"),
        "{err}"
    );
    let other = FalsoGit::default()
        .con(
            &format!("ls-tree --object-only {SHA} -- notes.md"),
            Ok("blob2"),
        )
        .con(&local, Ok("blob1"));
    assert_eq!(
        no_gestion_copies(&other, &d, &changed),
        Ok(()),
        "different blob"
    );
    let gone = FalsoGit::default()
        .con(&format!("ls-tree --object-only {SHA} -- notes.md"), Ok(""))
        .con(&local, Ok("blob1"));
    assert_eq!(
        no_gestion_copies(&gone, &d, &changed),
        Ok(()),
        "deleted in the branch"
    );
}

#[test]
fn every_rule_reports_at_once() {
    let g = gestion(None);
    let git = FalsoGit::default().con(
        &format!("diff --name-only origin/main...{SHA}"),
        Ok("src/a.py\nsrc/z.py"),
    );
    let errors = rules(&git, &delivery(g.path()));
    assert_eq!(errors.len(), 1, "{errors:?}");
}

// DELIVER-NATIVE-UNBLOCK C3: `gate_reglas` past the tope is a timeout, not
// a red; a unittest red refuses naming `modulo.test`.
#[test]
fn rules_timeout_is_a_timeout_not_a_red_and_red_names_its_tests() {
    use relay_engine::delivery_check::{reglas, Reglas};
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    let head = relay_core::testkit::repo::git::init(&app, "a.txt", "a\n").unwrap();
    let toml = |reglas: &str, tope: &str| {
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            format!("gate_reglas = \"{reglas}\"\n[topes]\nreglas_entrega_s = {tope}\n"),
        )
        .unwrap();
    };
    toml("exit 0", "30");
    assert!(matches!(
        reglas(&app, &head, &head, Some(&app)).unwrap(),
        Reglas::Pasa { .. }
    ));
    toml(
        "printf 'FAIL: test_x (mod.y)\\nFAILED (failures=1)\\n'; exit 1",
        "30",
    );
    match reglas(&app, &head, &head, Some(&app)).unwrap() {
        Reglas::Rechazo { motivo, fallos, .. } => {
            assert!(motivo.contains("reglas en rojo"), "{motivo}");
            assert_eq!(fallos, vec!["mod.y.test_x".to_string()], "{motivo}");
        }
        otro => panic!("red rules must refuse, got {otro:?}"),
    }
    toml("sleep 30", "0.2");
    assert!(matches!(
        reglas(&app, &head, &head, Some(&app)).unwrap(),
        Reglas::Expiro { .. }
    ));
}

// DELIVER-NATIVE-UNBLOCK C6: a failing quick phase rejects at once with its
// output; a project with only plain-string phases runs nothing early.
#[test]
fn quick_red_rejects_at_once_and_plain_strings_run_nothing() {
    let _isolated_home = isolated_home_with_one_slot();
    use relay_engine::delivery_check::quick;
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    // Su propio HEAD: `quick` lee la config del árbol juzgado y, sin repo
    // propio, git subiría al checkout que contiene el tempdir.
    relay_core::testkit::repo::git::init(&app, "a.txt", "a\n").unwrap();
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    let toml = |entrega: &str| {
        let texto = format!("gate_entrega = {entrega}\n");
        std::fs::write(app.join(".agent-relay/proyecto.toml"), &texto).unwrap();
        relay_core::testkit::repo::git::commit_file(
            &app,
            ".agent-relay/proyecto.toml",
            &texto,
            "config",
        )
        .unwrap();
    };
    toml(r#"[{cmd = "printf 'detalle-rojo\\n'; exit 1", quick = true}, "exit 0"]"#);
    let t = std::time::Instant::now();
    let rojo = quick(&app, &app).unwrap();
    eprintln!("QUICK {:?}\n{}", t.elapsed(), rojo.output);
    assert!(!rojo.ok, "{}", rojo.output);
    assert!(rojo.output.contains("detalle-rojo"), "{}", rojo.output);
    assert!(!rojo.timeout);
    assert!(
        rojo.phase.as_deref().unwrap_or("").contains("printf"),
        "{:?}",
        rojo.phase
    );
    toml(r#"[{cmd = "exit 0", quick = true}]"#);
    assert!(quick(&app, &app).unwrap().ok);
    toml(r#""exit 0""#);
    let nada = quick(&app, &app).unwrap();
    assert!(nada.ok && nada.output.is_empty(), "{}", nada.output);
}

// The quick phases are the judged tree's, not main's checkout: a branch cut
// before main declared a new phase must not run it (#1939, 2026-12-16).
#[test]
fn quick_reads_the_phases_of_the_judged_tree_not_the_checkout() {
    let _isolated_home = isolated_home_with_one_slot();
    use relay_engine::delivery_check::quick;
    let tmp = tempfile::tempdir().unwrap();
    let (main, arbol) = (tmp.path().join("main"), tmp.path().join("arbol"));
    for (dir, entrega) in [
        (
            &main,
            r#"[{cmd = "printf 'fase-de-main\\n'; exit 1", quick = true}]"#,
        ),
        (&arbol, r#"[{cmd = "exit 0", quick = true}]"#),
    ] {
        std::fs::create_dir_all(dir.join(".agent-relay")).unwrap();
        std::fs::write(
            dir.join(".agent-relay/proyecto.toml"),
            format!("gate_entrega = {entrega}\n"),
        )
        .unwrap();
    }
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(&arbol)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    relay_core::testkit::repo::init(&arbol).unwrap();
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-qm",
        "arbol",
    ]);
    let r = quick(&main, &arbol).unwrap();
    assert!(r.ok, "corre la fase de main: {}", r.output);
    assert!(!r.output.contains("fase-de-main"), "{}", r.output);
}

// SELECCION-ARBOL: the declared tree tests are quick phases too. A red one
// (a one-file project whose only test fails) rejects the delivery at once,
// before any gate is queued.
#[test]
fn quick_runs_the_declared_tree_tests_and_rejects_their_red() {
    let real_home = std::env::var_os("HOME").unwrap_or_default();
    let _isolated_home = isolated_home_with_one_slot();
    use relay_engine::delivery_check::quick;
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    // The nested cargo inherits the isolated HOME: `[entorno_dev]` pins the
    // toolchain and cargo dirs to the real home, or rustup auto-installs a
    // toolchain there (slow and networked).
    let config = format!(
        "gate_entrega = \"exit 0\"\n\
         tests_arbol = [\"-E 'test(rojo)'\"]\n\
         [entorno_dev]\n\
         RUSTUP_HOME = \"{home}/.rustup\"\n\
         CARGO_HOME = \"{home}/.cargo\"\n",
        home = relay_core::testkit::repo::escaped_path(Path::new(&real_home))
    );
    std::fs::write(app.join(".agent-relay/proyecto.toml"), &config).unwrap();
    // A one-file project whose only test is red: the declared tree test.
    // `[workspace]` stops cargo from climbing to a parent manifest (e.g. a
    // stray /private/tmp/Cargo.toml on the machine): the fixture is hermetic.
    std::fs::write(
        app.join("Cargo.toml"),
        "[package]\nname = \"mini\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(
        app.join("src/lib.rs"),
        "#[test]\nfn rojo() {\n    assert_eq!(1, 2, \"rojo de árbol\");\n}\n",
    )
    .unwrap();
    std::fs::create_dir_all(app.join(".config")).unwrap();
    std::fs::write(app.join(".config/nextest.toml"), "[profile.ci]\n").unwrap();
    // Su propio HEAD: `quick` lee la config del árbol juzgado y, sin repo
    // propio, git subiría al checkout que contiene el tempdir.
    relay_core::testkit::repo::git::init(&app, ".agent-relay/proyecto.toml", &config).unwrap();
    let rojo = quick(&app, &app).unwrap();
    assert!(
        !rojo.ok,
        "un test de árbol en rojo rechaza: {}",
        rojo.output
    );
    assert!(rojo.output.contains("rojo de árbol"), "{}", rojo.output);
    assert!(
        rojo.phase.as_deref().unwrap_or("").contains("nextest"),
        "{:?}",
        rojo.phase
    );
    assert!(!rojo.timeout);
}

// The criteria table of `entregar`: one row per ticket point with the
// file::symbol and test that cover it, or `fuera: <reason>`.
const TICKET_PUNTOS: &str = "# T-1 · demo\n\n## Qué hacer\n\n1. **First thing.** Do foo.\n\n2. **Second thing.** Do bar.\n\n## Criterio de cierre\n\n- Foo is covered by a test.\n- Bar is covered by a test.\n";

fn gestion_puntos(report: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let epic = dir.path().join("epic-x");
    for (rel, text) in [
        ("tickets/T-1.md", TICKET_PUNTOS),
        ("reports/T-1.md", report),
    ] {
        let path = epic.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

fn informe_criterios(tabla: &str) -> String {
    format!("{SHA}\n\n## Decisiones fuera del ticket\nNinguna\n\n## Criterios\n\n{tabla}\n")
}

fn fila(punto: &str, hace: &str, test: &str) -> String {
    format!("| {punto} | {hace} | {test} |\n")
}

fn git_arbol() -> FalsoGit {
    FalsoGit::default()
        .con(
            &format!("diff --name-only origin/main...{SHA}"),
            Ok("src/foo.rs\ntests/test_foo.rs\nsrc/bar.rs\ntests/test_bar.rs"),
        )
        .con(&format!("cat-file -e {SHA}:src/foo.rs"), Ok(""))
        .con(&format!("show {SHA}:src/foo.rs"), Ok("fn hacer_foo() {}\n"))
        .con(&format!("cat-file -e {SHA}:tests/test_foo.rs"), Ok(""))
        .con(
            &format!("show {SHA}:tests/test_foo.rs"),
            Ok("fn test_foo() {}\n"),
        )
        .con(&format!("cat-file -e {SHA}:src/bar.rs"), Ok(""))
        .con(&format!("show {SHA}:src/bar.rs"), Ok("fn hacer_bar() {}\n"))
        .con(&format!("cat-file -e {SHA}:tests/test_bar.rs"), Ok(""))
        .con(
            &format!("show {SHA}:tests/test_bar.rs"),
            Ok("fn test_bar() {}\n"),
        )
}

fn tabla_completa() -> String {
    format!(
        "| punto | qué lo hace | test que lo cubre |\n|---|---|---|\n{}{}{}{}",
        fila("1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila("2", "src/bar.rs::hacer_bar", "tests/test_bar.rs::test_bar"),
        fila("C1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila("C2", "src/bar.rs::hacer_bar", "tests/test_bar.rs::test_bar"),
    )
}

#[test]
fn the_ticket_parser_reads_task_points_and_closing_bullets_in_order() {
    let puntos = puntos_del_ticket(TICKET_PUNTOS);
    let ids: Vec<&str> = puntos.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["1", "2", "C1", "C2"], "{puntos:?}");
    // A decimal in the prose is not a point.
    let con_decimal = format!("{TICKET_PUNTOS}\nHubo 1.7 pedidos por ticket.\n");
    assert_eq!(puntos_del_ticket(&con_decimal).len(), 4);
    // A ticket without those sections names no points.
    assert!(puntos_del_ticket("# T-9\n\n## Cambios\n\n- nada\n").is_empty());
}

/// Gestion with the points ticket on disk and no report yet.
fn gestion_solo_ticket() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("epic-x/tickets/T-1.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, TICKET_PUNTOS).unwrap();
    dir
}

/// REPORTE-SECCIONES-GENERADAS (1): the created template carries
/// `## Criterios` with one marked row per ticket point — the same list
/// `criterios` demands — so the dev only fills each row's result.
#[test]
fn la_plantilla_creada_trae_una_fila_por_punto_del_ticket() {
    let g = gestion_solo_ticket();
    let creada = crear_reporte_si_falta(g.path(), "T-1", Some("abcdef12"), &paths(&["src/foo.rs"]))
        .unwrap()
        .expect("el reporte se crea desde la plantilla");
    let texto = std::fs::read_to_string(&creada).unwrap();
    assert!(texto.contains("| punto |"), "{texto}");
    for id in ["1", "2", "C1", "C2"] {
        assert!(
            texto.lines().any(|l| l.starts_with(&format!("| {id} |"))),
            "falta la fila del punto {id}:\n{texto}"
        );
    }
}

/// REPORTE-SECCIONES-GENERADAS (2): a diff that does not touch the state
/// machine gets no `## Transiciones` problem (even in an opted-in
/// project), the delivery template does not carry the section, and
/// `completar_reporte` removes the untouched launch section.
#[test]
fn sin_archivos_de_la_maquina_no_se_exige_transiciones() {
    let g = gestion_solo_ticket();
    let creada = crear_reporte_si_falta(g.path(), "T-1", Some("abcdef12"), &paths(&["src/foo.rs"]))
        .unwrap()
        .expect("el reporte se crea desde la plantilla");
    let texto = std::fs::read_to_string(&creada).unwrap();
    assert!(!texto.contains("## Transiciones"), "{texto}");

    let dir = tempfile::tempdir().unwrap();
    let ruta = dir.path().join("T-1.md");
    std::fs::write(&ruta, plantilla_en_lanzamiento("T-1")).unwrap();
    completar_reporte(&ruta, "abcdef12", &paths(&["src/foo.rs"]));
    let completado = std::fs::read_to_string(&ruta).unwrap();
    assert!(!completado.contains("## Transiciones"), "{completado}");

    let proj = tempfile::tempdir().unwrap();
    let conf = proj.path().join(".agent-relay");
    std::fs::create_dir_all(&conf).unwrap();
    std::fs::write(conf.join("proyecto.toml"), "maquina_transiciones = true\n").unwrap();
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nNinguna\n"));
    let git = FalsoGit::default().con(
        &format!("diff --name-only origin/main...{SHA}"),
        Ok("src/foo.rs\n"),
    );
    let d = Delivery {
        project: proj.path(),
        gestion: g.path(),
        base: "base",
        sha: SHA,
        ticket: Some("T-1"),
    };
    assert_eq!(report_cites(&git, &d), Ok(()));
}

/// REPORTE-SECCIONES-GENERADAS (2): a diff that touches the state machine
/// (`docs/MAQUINA.md`, the declared contract file) does demand
/// `## Transiciones`: the template carries it, `completar_reporte` keeps
/// it, and a report without it is refused naming the section.
#[test]
fn con_archivos_de_la_maquina_si_se_exige_transiciones() {
    let g = gestion_solo_ticket();
    let creada = crear_reporte_si_falta(
        g.path(),
        "T-1",
        Some("abcdef12"),
        &paths(&["docs/MAQUINA.md"]),
    )
    .unwrap()
    .expect("el reporte se crea desde la plantilla");
    let texto = std::fs::read_to_string(&creada).unwrap();
    assert!(texto.contains("## Transiciones"), "{texto}");

    let dir = tempfile::tempdir().unwrap();
    let ruta = dir.path().join("T-1.md");
    std::fs::write(&ruta, plantilla_en_lanzamiento("T-1")).unwrap();
    completar_reporte(&ruta, "abcdef12", &paths(&["docs/MAQUINA.md"]));
    let completado = std::fs::read_to_string(&ruta).unwrap();
    assert!(completado.contains("## Transiciones"), "{completado}");

    let proj = tempfile::tempdir().unwrap();
    let conf = proj.path().join(".agent-relay");
    std::fs::create_dir_all(&conf).unwrap();
    std::fs::write(conf.join("proyecto.toml"), "maquina_transiciones = true\n").unwrap();
    let g = gestion(Some("abcdef12\n## Decisiones fuera del ticket\nNinguna\n"));
    let git = FalsoGit::default().con(
        &format!("diff --name-only origin/main...{SHA}"),
        Ok("docs/MAQUINA.md\n"),
    );
    let d = Delivery {
        project: proj.path(),
        gestion: g.path(),
        base: "base",
        sha: SHA,
        ticket: Some("T-1"),
    };
    let err = report_cites(&git, &d).err().unwrap_or_default();
    assert!(err.contains("## Transiciones"), "{err}");
}

#[test]
fn a_report_missing_a_point_row_is_refused_naming_the_point() {
    let tabla = format!(
        "| punto | qué lo hace | test que lo cubre |\n|---|---|---|\n{}{}{}",
        fila("1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila("C1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila("C2", "src/bar.rs::hacer_bar", "tests/test_bar.rs::test_bar"),
    );
    let g = gestion_puntos(&informe_criterios(&tabla));
    let err = criterios(&git_arbol(), &delivery(g.path()))
        .err()
        .unwrap_or_default();
    assert!(err.contains("punto 2"), "{err}");
    assert!(!err.contains("punto C1"), "{err}");
}

#[test]
fn a_cited_test_missing_from_the_commit_tree_is_refused() {
    let tabla = format!(
        "| punto | qué lo hace | test que lo cubre |\n|---|---|---|\n{}{}{}{}",
        fila("1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila("2", "src/bar.rs::hacer_bar", "tests/test_bar.rs::test_bar"),
        fila(
            "C1",
            "src/foo.rs::hacer_foo",
            "tests/test_missing.rs::test_missing"
        ),
        fila("C2", "src/bar.rs::hacer_bar", "tests/test_bar.rs::test_bar"),
    );
    let g = gestion_puntos(&informe_criterios(&tabla));
    let git = git_arbol().con(
        &format!("cat-file -e {SHA}:tests/test_missing.rs"),
        Err("not found"),
    );
    let err = criterios(&git, &delivery(g.path()))
        .err()
        .unwrap_or_default();
    assert!(err.contains("C1"), "{err}");
    assert!(err.contains("tests/test_missing.rs"), "{err}");
}

#[test]
fn an_unrelated_test_neither_in_the_diff_nor_at_the_base_is_refused() {
    let tabla = format!(
        "| punto | qué lo hace | test que lo cubre |\n|---|---|---|\n{}{}{}{}",
        fila("1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila("2", "src/bar.rs::hacer_bar", "tests/test_bar.rs::test_bar"),
        fila(
            "C1",
            "src/foo.rs::hacer_foo",
            "tests/test_ajeno.rs::test_ajeno"
        ),
        fila("C2", "src/bar.rs::hacer_bar", "tests/test_bar.rs::test_bar"),
    );
    let g = gestion_puntos(&informe_criterios(&tabla));
    // The foreign test file exists in the tree but nothing in the diff
    // touches it and the base never had it.
    let git = git_arbol()
        .con(&format!("cat-file -e {SHA}:tests/test_ajeno.rs"), Ok(""))
        .con(
            &format!("show {SHA}:tests/test_ajeno.rs"),
            Ok("fn test_ajeno() {}\n"),
        )
        .con("show base:tests/test_ajeno.rs", Err("exists in no tree"));
    let err = criterios(&git, &delivery(g.path()))
        .err()
        .unwrap_or_default();
    assert!(err.contains("C1"), "{err}");
    assert!(err.contains("tests/test_ajeno.rs::test_ajeno"), "{err}");
}

#[test]
fn an_out_of_scope_row_passes_without_tree_checks() {
    let tabla = format!(
        "| punto | qué lo hace | test que lo cubre |\n|---|---|---|\n{}{}{}{}",
        fila("1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila("2", "fuera: bar se mueve a otro ticket", "—"),
        fila("C1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila(
            "C2",
            "src/no_existe.rs::nada",
            "fuera: sin cambio de conducta"
        ),
    );
    let g = gestion_puntos(&informe_criterios(&tabla));
    // `fuera:` rows cite files that are not even stubbed in the tree:
    // they pass without any tree check.
    assert_eq!(criterios(&git_arbol(), &delivery(g.path())), Ok(()));
}

#[test]
fn a_complete_criteria_report_passes_every_delivery_rule() {
    let g = gestion_puntos(&informe_criterios(&tabla_completa()));
    assert_eq!(
        rules(&git_arbol(), &delivery(g.path())),
        Vec::<String>::new()
    );
}

const TICKET_ENGLISH: &str = "# T-1 · demo\n\n## What to do\n\n1. **First thing.** Do foo.\n\n2. **Second thing.** Do bar.\n\n## Done when\n\n- Foo is covered by a test.\n- Bar is covered by a test.\n";

fn gestion_ticket(ticket: &str, report: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let epic = dir.path().join("epic-x");
    for (rel, text) in [("tickets/T-1.md", ticket), ("reports/T-1.md", report)] {
        let path = epic.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn the_ticket_parser_reads_english_headings_in_any_case() {
    let puntos = puntos_del_ticket(TICKET_ENGLISH);
    let ids: Vec<&str> = puntos.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["1", "2", "C1", "C2"], "{puntos:?}");
    let mayusculas = TICKET_ENGLISH
        .replace("## What to do", "## WHAT TO DO")
        .replace("## Done when", "## CLOSE");
    let puntos = puntos_del_ticket(&mayusculas);
    let ids: Vec<&str> = puntos.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["1", "2", "C1", "C2"], "{puntos:?}");
}

#[test]
fn an_english_ticket_missing_a_point_row_is_refused_naming_the_point() {
    let tabla = format!(
        "| point | what implements it | covering test |\n|---|---|---|\n{}{}{}",
        fila("1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila("C1", "src/foo.rs::hacer_foo", "tests/test_foo.rs::test_foo"),
        fila("C2", "src/bar.rs::hacer_bar", "tests/test_bar.rs::test_bar"),
    );
    let g = gestion_ticket(TICKET_ENGLISH, &informe_criterios(&tabla));
    let err = criterios(&git_arbol(), &delivery(g.path()))
        .err()
        .unwrap_or_default();
    assert!(err.contains("punto 2"), "{err}");
    assert!(!err.contains("punto C1"), "{err}");
}

#[test]
fn a_task_section_without_numbered_points_is_refused_instead_of_going_quiet() {
    for ticket in [
        "# T-1\n\n## Qué hacer\n\nNada numerado aquí.\n",
        "# T-1\n\n## What to do\n\nNo numbered points here.\n",
    ] {
        let g = gestion_ticket(ticket, &informe_criterios(&tabla_completa()));
        let err = criterios(&git_arbol(), &delivery(g.path()))
            .err()
            .unwrap_or_default();
        assert!(err.contains("sin puntos numerados"), "{ticket}: {err}");
    }
}

#[test]
fn a_close_section_without_bullets_is_refused_instead_of_going_quiet() {
    let ticket =
        "# T-1\n\n## Qué hacer\n\n1. **First thing.** Do foo.\n\n## Close\n\nNo bullets here.\n";
    let g = gestion_ticket(ticket, &informe_criterios(&tabla_completa()));
    let err = criterios(&git_arbol(), &delivery(g.path()))
        .err()
        .unwrap_or_default();
    assert!(err.contains("sin viñetas"), "{err}");
}

// ENTREGA-SIN-REPETIR-SUITE: las fases estáticas rápidas (fmt, locks, clippy)
// corren antes que los tests de árbol: un rojo de test no esconde un fmt roto.
#[test]
fn quick_runs_the_static_phases_before_the_tree_tests() {
    let real_home = std::env::var_os("HOME").unwrap_or_default();
    let _isolated_home = isolated_home_with_one_slot();
    use relay_engine::delivery_check::quick;
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    let marca = app.join("marca.txt");
    // The nested cargo inherits the isolated HOME: `[entorno_dev]` pins the
    // toolchain and cargo dirs to the real home (same fixture as the tree
    // test above).
    let config = format!(
        "gate_entrega = [{{ cmd = \"echo fmt >> {marca}\", quick = true }}]\n\
         tests_arbol = [\"-E 'test(rojo)'\"]\n\
         [entorno_dev]\n\
         RUSTUP_HOME = \"{home}/.rustup\"\n\
         CARGO_HOME = \"{home}/.cargo\"\n",
        marca = relay_core::testkit::repo::escaped_path(&marca),
        home = relay_core::testkit::repo::escaped_path(Path::new(&real_home))
    );
    std::fs::write(app.join(".agent-relay/proyecto.toml"), &config).unwrap();
    std::fs::write(
        app.join("Cargo.toml"),
        "[package]\nname = \"mini\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(
        app.join("src/lib.rs"),
        "#[test]\nfn rojo() {\n    assert_eq!(1, 2, \"rojo de árbol\");\n}\n",
    )
    .unwrap();
    std::fs::create_dir_all(app.join(".config")).unwrap();
    std::fs::write(app.join(".config/nextest.toml"), "[profile.ci]\n").unwrap();
    // Own HEAD: `quick` reads the judged tree's config.
    relay_core::testkit::repo::git::init(&app, ".agent-relay/proyecto.toml", &config).unwrap();
    let rojo = quick(&app, &app).unwrap();
    assert!(!rojo.ok, "el test de árbol rojo rechaza: {}", rojo.output);
    assert!(
        marca.exists(),
        "la fase estática corre antes que el test de árbol: {}",
        rojo.output
    );
}
