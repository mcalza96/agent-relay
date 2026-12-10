//! Another gestion's demand without the Python sweep (SWEEP-OFF removed the
//! memo writer): the reader computes a stale memo and memoizes it, so an
//! idle project no longer reads as «espera» and caps the others at their
//! fair share (2026-12-08: agent-relay held 4/12 while portafolio sat idle).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;

fn gestion(dir: &Path, nombre: &str) -> std::path::PathBuf {
    let g = dir.join(nombre);
    std::fs::create_dir_all(g.join("inbox/.lanzar")).unwrap();
    std::fs::create_dir_all(g.join("epic-x")).unwrap();
    std::fs::write(
        g.join("epic-x/STATUS.md"),
        "| Ticket | Title | Owner | State |\n|---|---|---|---|\n",
    )
    .unwrap();
    g
}

#[test]
fn a_stale_memo_is_computed_and_an_idle_gestion_has_no_demand() {
    let tmp = tempfile::tempdir().unwrap();
    let casa = tmp.path().join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    let a = gestion(tmp.path(), "a-gestion");
    let b = gestion(tmp.path(), "b-gestion");
    let sin_inbox = tmp.path().join("c-gestion");
    let mut registro = String::new();
    for (repo, g) in [("a", &a), ("b", &b), ("c", &sin_inbox)] {
        registro.push_str(&format!(
            "[[proyecto]]\nrepo = \"{}\"\ngestion = \"{}\"\n",
            tmp.path().join(repo).display(),
            g.display()
        ));
    }
    std::fs::write(casa.join("proyectos.toml"), registro).unwrap();
    let memo = tmp.path().join("memo");
    let ahora = 1_800_000_000.0;
    let real_b = std::fs::canonicalize(&b).unwrap();
    let real_b = real_b.to_string_lossy();
    // No memo yet: the old reader answered «demand» forever.
    assert_eq!(
        relay_engine::contexto::memo_de_demanda(&memo, &real_b, 0, Some(ahora)),
        None
    );
    let entrada = relay_engine::proyeccion::Entrada {
        gestion: &a,
        casa: Some(&casa),
        ahora_min: Some(600),
        ahora_epoch: Some(ahora),
        memo_dir: &memo,
        registros_linea: None,
        estados: None,
    };
    let p = relay_engine::proyeccion::leer(&entrada, &relay_engine::proyeccion::CliDiffs);
    assert!(p.cupo.puede, "{:?}", p.cupo.motivo);
    // The reader computed B (idle: nothing launchable) and memoized it.
    assert_eq!(
        relay_engine::contexto::memo_de_demanda(&memo, &real_b, 0, Some(ahora + 60.0)),
        Some(false)
    );
    // A memo older than one sweep is stale again.
    assert_eq!(
        relay_engine::contexto::memo_de_demanda(&memo, &real_b, 0, Some(ahora + 121.0)),
        None
    );
    // The old fail-closed reader still answers «demand» for unknown memos
    // (kept for `plan.demanda`), but the quota no longer goes through it.
    assert!(relay_engine::contexto::demanda_de_barrido(
        &memo,
        &real_b,
        0,
        Some(ahora + 121.0)
    ));
}
