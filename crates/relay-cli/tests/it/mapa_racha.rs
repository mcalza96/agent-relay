//! MAPA-EXPLORACION: `relay mapa racha` counts a dev session's reads
//! without an edit in the core store; after the threshold each new
//! objective prints the `[mapa] consulta` output once, an edit restarts
//! the count, and a missing program fails open (empty stdout, exit 0). On main the subcommand does not exist, so
//! these fail on the exit/stdout assertions, not on an import error.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

fn proyecto(consulta: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let wt = dir.path().join("wt");
    let estado = dir.path().join("estado");
    std::fs::create_dir_all(wt.join(".agent-relay")).expect("config dir");
    std::fs::write(
        wt.join(".agent-relay/proyecto.toml"),
        format!("[mapa]\nconsulta = \"{consulta}\"\nracha = 6\n"),
    )
    .expect("config");
    (dir, wt, estado)
}

fn racha(
    wt: &Path,
    estado: &Path,
    sesion: &str,
    herramienta: &str,
    objetivo: &str,
) -> (i32, String) {
    let out = relay_core::testkit::bin::relay!()
        .args([
            "mapa",
            "racha",
            sesion,
            "--herramienta",
            herramienta,
            "--objetivo",
            objetivo,
        ])
        .current_dir(wt)
        .env("AGENT_RELAY_MAPA_DIR", estado)
        .output()
        .expect("relay runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
    )
}

#[test]
fn the_sixth_read_answers_each_new_objective_once_and_an_edit_restarts() {
    let (_dir, wt, estado) = proyecto("echo MAPA-OK {q}");
    for i in 1..6 {
        let (code, out) = racha(&wt, &estado, "ses-1", "read", "src/a.rs");
        assert_eq!(code, 0);
        assert_eq!(out, "", "read {i} of 6 prints nothing: {out}");
    }
    let (code, out) = racha(&wt, &estado, "ses-1", "read", "src/b.rs");
    assert_eq!(code, 0);
    assert!(
        out.contains("MAPA-OK") && out.contains("src/b.rs") && !out.contains("src/a.rs"),
        "the 6th read queries only the objective just read: {out}"
    );
    let (code, out) = racha(&wt, &estado, "ses-1", "read", "src/c.rs");
    assert_eq!(code, 0);
    assert!(
        out.contains("src/c.rs") && !out.contains("src/b.rs"),
        "a new objective after the threshold is queried on its own: {out}"
    );
    let (code, out) = racha(&wt, &estado, "ses-1", "read", "src/c.rs");
    assert_eq!(code, 0);
    assert_eq!(out, "", "the same objective is not repeated: {out}");

    let (code, out) = racha(&wt, &estado, "ses-1", "edit", "src/a.rs");
    assert_eq!(code, 0);
    assert_eq!(out, "", "an edit prints nothing: {out}");
    for i in 1..6 {
        let (code, out) = racha(&wt, &estado, "ses-1", "grep", "patron");
        assert_eq!(code, 0);
        assert_eq!(
            out, "",
            "after the edit, read {i} of 6 prints nothing: {out}"
        );
    }
    let (code, out) = racha(&wt, &estado, "ses-1", "grep", "patron");
    assert_eq!(code, 0);
    assert!(
        out.contains("MAPA-OK"),
        "a fresh streak answers again: {out}"
    );
}

#[test]
fn two_objectives_are_consulted_one_at_a_time() {
    let (_dir, wt, estado) = proyecto("echo Q={q}");
    let mut sexta = String::new();
    for _ in 0..6 {
        sexta = racha(&wt, &estado, "ses-3", "read", "src/a.rs").1;
    }
    assert!(
        sexta.contains("Q=src/a.rs"),
        "the 6th read answers a.rs: {sexta}"
    );
    let (code, out) = racha(&wt, &estado, "ses-3", "read", "src/b.rs");
    assert_eq!(code, 0);
    assert!(
        out.contains("Q=src/b.rs") && !out.contains("src/a.rs"),
        "the next objective is queried on its own, not joined: {out}"
    );
}

#[test]
fn an_unresolved_answer_is_not_injected() {
    let (_dir, wt, estado) = proyecto("echo did not resolve: nada");
    let mut out = String::new();
    for _ in 0..6 {
        out = racha(&wt, &estado, "ses-4", "read", "src/a.rs").1;
    }
    assert_eq!(out, "", "the index error line is not a map: {out}");
    let eventos = std::fs::read_to_string(estado.join("eventos.jsonl")).unwrap_or_default();
    assert!(!eventos.contains("mapa-inyectado"), "{eventos}");
}

#[test]
fn a_missing_query_program_returns_empty_and_exit_zero() {
    let (_dir, wt, estado) = proyecto("programa-que-no-existe-xyz {q}");
    for i in 1..=7 {
        let (code, out) = racha(&wt, &estado, "ses-2", "glob", "*.rs");
        assert_eq!(code, 0, "call {i} exits 0 even when the query cannot run");
        assert_eq!(out, "", "call {i} prints nothing: {out}");
    }
}

#[test]
fn consulta_runs_the_config_template_for_the_worktree() {
    let (_dir, wt, estado) = proyecto("echo MAPA-C {q} {worktree}");
    let out = relay_core::testkit::bin::relay!()
        .args([
            "mapa",
            "consulta",
            &wt.to_string_lossy(),
            "--q",
            "buscar esto",
        ])
        .env("AGENT_RELAY_MAPA_DIR", &estado)
        .output()
        .expect("relay runs");
    assert_eq!(out.status.code(), Some(0));
    let texto = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        texto.contains("MAPA-C buscar esto") && texto.contains(&*wt.to_string_lossy()),
        "{texto}"
    );
    // No config at all: still fail-open.
    let sin = tempfile::tempdir().expect("tempdir");
    let out = relay_core::testkit::bin::relay!()
        .args([
            "mapa",
            "consulta",
            &sin.path().to_string_lossy(),
            "--q",
            "x",
        ])
        .output()
        .expect("relay runs");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
}

// CODEGRAPH-AL-BUSCAR: la búsqueda recursiva de un identificador adjunta la
// definición y los llamadores del índice que ya esté en el worktree. Los
// dobles son `#!/bin/sh` (Windows no tiene sh).
#[cfg(unix)]
fn shim(dir: &Path, nombre: &str, guion: &str) {
    let ruta = dir.join(nombre);
    std::fs::write(&ruta, guion).expect("shim");
    relay_core::fs::make_executable(&ruta).expect("permisos del shim");
}

#[cfg(unix)]
fn racha_con_simbolo(wt: &Path, estado: &Path, path: &Path, simbolo: &str) -> (i32, String) {
    let out = relay_core::testkit::bin::relay!()
        .args([
            "mapa",
            "racha",
            "ses-9",
            "--herramienta",
            "grep",
            "--objetivo",
            "Racha crates",
            "--simbolo",
            simbolo,
        ])
        .current_dir(wt)
        .env("AGENT_RELAY_MAPA_DIR", estado)
        .env(
            "PATH",
            format!(
                "{}:{}",
                path.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .output()
        .expect("relay runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
    )
}

#[cfg(unix)]
#[test]
fn una_busqueda_de_identificador_adjunta_el_indice_y_mide() {
    let (dir, wt, estado) = proyecto("echo MAPA-NORMAL");
    std::fs::write(wt.join("mcview.toml"), "[project]\n").expect("mcview.toml");
    let shims = dir.path().join("shims");
    std::fs::create_dir_all(&shims).expect("shims");
    shim(&shims, "mcview", "#!/bin/sh\necho \"ORIENT $@\"\n");
    let (code, out) = racha_con_simbolo(&wt, &estado, &shims, "Racha");
    assert_eq!(code, 0);
    assert!(out.contains("(mcview)"), "{out}");
    assert!(out.contains("ORIENT --orient Racha --no-twins"), "{out}");
    let eventos = std::fs::read_to_string(estado.join("eventos.jsonl")).expect("eventos");
    assert!(
        eventos.contains("\"evento\":\"mapa-busqueda\"")
            && eventos.contains("\"indice\":\"mcview\"")
            && eventos.contains("\"simbolo\":\"Racha\""),
        "{eventos}"
    );
}

#[cfg(unix)]
#[test]
fn con_codegraph_la_busqueda_pide_definicion_y_llamadores() {
    let (dir, wt, estado) = proyecto("echo MAPA-NORMAL");
    std::fs::create_dir_all(wt.join(".codegraph")).expect(".codegraph");
    std::fs::write(wt.join("mcview.toml"), "[project]\n").expect("mcview.toml");
    let shims = dir.path().join("shims");
    std::fs::create_dir_all(&shims).expect("shims");
    shim(&shims, "codegraph", "#!/bin/sh\necho \"CG $@\"\n");
    let (code, out) = racha_con_simbolo(&wt, &estado, &shims, "Racha");
    assert_eq!(code, 0);
    assert!(out.contains("(codegraph)"), "{out}");
    assert!(out.contains("CG query Racha"), "{out}");
    assert!(out.contains("CG callers Racha"), "{out}");
}

// CODEGRAPH-SIN-INDICE: with no index, a timeout or a failure the dev sees
// the motive and the map log keeps it; the grep is never blocked.
#[cfg(unix)]
#[test]
fn sin_indice_timeout_o_fallo_el_dev_ve_el_motivo_y_queda_en_el_log() {
    let (dir, wt, estado) = proyecto("echo MAPA-NORMAL");
    let shims = dir.path().join("shims");
    std::fs::create_dir_all(&shims).expect("shims");
    let (code, out) = racha_con_simbolo(&wt, &estado, &shims, "Racha");
    assert_eq!(code, 0);
    assert!(
        out.contains("índice de código no disponible: sin-indice"),
        "{out}"
    );
    let eventos = std::fs::read_to_string(estado.join("eventos.jsonl")).expect("eventos");
    assert!(
        eventos.contains("\"motivo\":\"sin-indice\"") && eventos.contains("\"indice\":\"-\""),
        "{eventos}"
    );

    std::fs::write(wt.join("mcview.toml"), "[project]\n").expect("mcview.toml");
    shim(&shims, "mcview", "#!/bin/sh\nexit 1\n");
    let (code, out) = racha_con_simbolo(&wt, &estado, &shims, "Racha");
    assert_eq!(code, 0);
    assert!(
        out.contains("índice de código no disponible: fallo"),
        "{out}"
    );

    std::fs::write(
        wt.join(".agent-relay/proyecto.toml"),
        "[mapa]\nconsulta = \"echo MAPA-NORMAL\"\nracha = 6\ntimeout_s = 1\n",
    )
    .expect("config");
    shim(&shims, "mcview", "#!/bin/sh\nsleep 5\n");
    let (code, out) = racha_con_simbolo(&wt, &estado, &shims, "Racha");
    assert_eq!(code, 0);
    assert!(
        out.contains("índice de código no disponible: timeout"),
        "{out}"
    );
    let eventos = std::fs::read_to_string(estado.join("eventos.jsonl")).expect("eventos");
    assert!(eventos.contains("\"motivo\":\"timeout\""), "{eventos}");
}
