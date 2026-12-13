//! MAPA-COMPACTACION: after a compaction the session receives
//! `## Mapa de lo que ya cambiaste` over its changed files, once; without
//! `[mapa] compactacion` (or with a missing program) nothing is added and
//! the anchor reinjection proceeds exactly as before.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::proyecto::MapaCfg;
use relay_engine::despertar_ancla::{
    anclas_entregadas, anotar_ancla, anotar_mapa, debe_traer_ancla, debe_traer_mapa, filas_ancla,
    huella, mapas_entregados,
};
use relay_engine::lanzador::mapa;
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

fn config(compactacion: Option<&str>) -> MapaCfg {
    MapaCfg {
        comando: "true".to_string(),
        consulta: None,
        racha: 6,
        alta: None,
        duplicados: None,
        preparar: Vec::new(),
        compactacion: compactacion.map(str::to_string),
        max_chars: 4000,
        timeout_s: 10,
    }
}

/// A repo whose base commit holds `a.rs`/`b.rs`, then `a.rs` committed on
/// top and `b.rs` left modified: two changed files against the base.
fn repo(d: &Path) -> (std::path::PathBuf, String) {
    let wt = d.join("wt");
    std::fs::create_dir_all(&wt).unwrap();
    git(&wt, &["init", "-q", "-b", "main"]);
    git(&wt, &["config", "user.email", "t@example.test"]);
    git(&wt, &["config", "user.name", "T"]);
    git(&wt, &["config", "commit.gpgsign", "false"]);
    std::fs::write(wt.join("a.rs"), "a0\n").unwrap();
    std::fs::write(wt.join("b.rs"), "b0\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-qm", "base"]);
    let base = String::from_utf8(
        Command::new("git")
            .current_dir(&wt)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    std::fs::write(wt.join("a.rs"), "a1\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-qm", "a"]);
    std::fs::write(wt.join("b.rs"), "b1\n").unwrap();
    (wt, base)
}

#[test]
fn compacted_session_with_two_changed_files_gets_the_section_once() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());
    let cfg = config(Some("echo MAPA {files}"));
    // The ticket primitive, through its top-level relay_engine::mapa path.
    let (seccion, medicion) = relay_engine::mapa::tras_compactar(Some(&cfg), &wt, &wt, &base);
    let cuerpo = seccion.expect("two changed files and echo: the section is included");
    assert!(
        cuerpo.starts_with("## Mapa de lo que ya cambiaste"),
        "{cuerpo}"
    );
    assert!(cuerpo.contains("MAPA a.rs b.rs"), "{cuerpo}");
    assert_eq!(medicion.motivo, None);
    assert_eq!(
        medicion.archivos,
        vec!["a.rs".to_string(), "b.rs".to_string()]
    );

    // Once only: the compaction probes true on the first pass; recording
    // the delivery moves the probe ts past the compaction, so a second
    // pass without a new compaction does not repeat the section.
    let sala = d.path().join("inbox");
    std::fs::create_dir_all(&sala).unwrap();
    assert!(debe_traer_mapa(Some(true)));
    assert!(!debe_traer_mapa(Some(false)));
    assert!(!debe_traer_mapa(None));
    assert!(mapas_entregados(&sala).is_empty());
    anotar_mapa(&sala, "ses-1", 1_000.0);
    assert_eq!(mapas_entregados(&sala).get("ses-1"), Some(&1_000.0));
    // A fresh compaction (probe true again against the recorded ts) is
    // the only way the section goes out a second time.
    assert!(debe_traer_mapa(Some(true)));
}

#[test]
fn without_compactacion_or_program_nothing_is_added_and_anchor_stands() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());

    let sin = config(None);
    let (seccion, medicion) = mapa::tras_compactar(Some(&sin), &wt, &wt, &base);
    assert_eq!(seccion, None, "sin [mapa] compactacion no se agrega nada");
    assert_eq!(medicion.motivo, Some("sin-config"));
    let (seccion, medicion) = mapa::tras_compactar(None, &wt, &wt, &base);
    assert_eq!(seccion, None);
    assert_eq!(medicion.motivo, Some("sin-config"));

    let roto = config(Some("relay-no-existe-xyz {files}"));
    let (seccion, medicion) = mapa::tras_compactar(Some(&roto), &wt, &wt, &base);
    assert_eq!(seccion, None, "un comando inexistente omite el mapa");
    assert_eq!(medicion.motivo, Some("sin-programa"));
    assert_eq!(medicion.archivos.len(), 2);

    // The anchor reinjection is untouched: compacted sessions still get
    // the anchor exactly once (existing ANCLA-UNA-VEZ behavior).
    let casa = tempfile::tempdir().unwrap();
    let root = casa.path();
    let texto = "| Id | Status |\n| D-1 | open |\n";
    let h = huella(texto);
    anotar_ancla(root, "PM-x", "ses-1", &h, 1_000.0, &filas_ancla(texto));
    let registro = anclas_entregadas(root);
    assert!(debe_traer_ancla(&registro, "PM-x", "ses-1", &h, Some(true)));
    assert!(!debe_traer_ancla(
        &registro,
        "PM-x",
        "ses-1",
        &h,
        Some(false)
    ));
    assert!(!debe_traer_ancla(&registro, "PM-x", "ses-1", &h, None));
}
