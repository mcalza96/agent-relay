//! The native launcher's machine quota asks the real demand of the other
//! gestiones (#1369), not `|_| true`: an idle project no longer holds the
//! others at their fair share (2026-12-08: 4/12 with portafolio idle).

#![allow(clippy::expect_used, clippy::unwrap_used)]

fn gestion(dir: &std::path::Path, nombre: &str) -> std::path::PathBuf {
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
fn an_idle_gestion_does_not_cap_the_busy_one_at_its_fair_share() {
    let tmp = tempfile::tempdir().unwrap();
    let casa = tmp.path().join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    let a = gestion(tmp.path(), "a-gestion");
    let b = gestion(tmp.path(), "b-gestion");
    let mut registro = String::new();
    for (repo, g) in [("a", &a), ("b", &b)] {
        registro.push_str(&format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            tmp.path().join(repo).display(),
            g.display()
        ));
    }
    std::fs::write(casa.join("proyectos.toml"), registro).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    // Fair share of 12 over two projects is 6; A already runs 7.
    let (puede, motivo) = relay_engine::lanzador::cupo_maquina::puede(
        &a,
        7,
        relay_engine_base::cupo::Tipo::Dev,
        &|_| Some(false),
        &relay_engine_base::cupo::Recursos::default(),
    );
    assert!(puede, "{motivo:?}");
}

/// REVISORES-FUERA-DEL-CUPO: the two lanes count only their own live
/// requests: with the dev lane full a lens still fits, and with the review
/// round full the next dev still does.
#[test]
fn each_lane_counts_only_its_own_requests() {
    use relay_engine_base::cupo::{Recursos, Tipo};
    let tmp = tempfile::tempdir().unwrap();
    let casa = tmp.path().join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(
        casa.join("config.toml"),
        "[topes]\ndevs_maquina = 6\nrevisores_maquina = 3\n",
    )
    .unwrap();
    let a = gestion(tmp.path(), "a-gestion");
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let puede = |vivos, tipo| {
        relay_engine::lanzador::cupo_maquina::puede(
            &a,
            vivos,
            tipo,
            &|_| Some(false),
            &Recursos::default(),
        )
    };
    // A count no cap admits closes only its own lane.
    assert!(!puede(usize::MAX / 2, Tipo::Dev).0, "the dev lane is full");
    assert!(
        puede(0, Tipo::Revisor).0,
        "the review lane is not the dev's"
    );
    assert!(
        !puede(usize::MAX / 2, Tipo::Revisor).0,
        "the review lane is full"
    );
    let (dev, motivo) = puede(5, Tipo::Dev);
    assert!(
        dev,
        "a full review round does not hold the sixth dev: {motivo:?}"
    );
}

#[test]
fn a_paused_gestion_with_pending_rows_does_not_hold_a_share() {
    let tmp = tempfile::tempdir().unwrap();
    let casa = tmp.path().join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    let a = gestion(tmp.path(), "a-gestion");
    let b = gestion(tmp.path(), "b-gestion");
    std::fs::write(
        b.join("epic-x/STATUS.md"),
        "| Ticket | Title | Owner | State |\n|---|---|---|---|\n| B-1 | b | claude | pending |\n",
    )
    .unwrap();
    let mut registro = String::new();
    for (repo, g) in [("a", &a), ("b", &b)] {
        registro.push_str(&format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            tmp.path().join(repo).display(),
            g.display()
        ));
    }
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let puede = || {
        relay_engine::lanzador::cupo_maquina::puede(
            &a,
            7,
            relay_engine_base::cupo::Tipo::Dev,
            &|_| Some(false),
            &relay_engine_base::cupo::Recursos::default(),
        )
    };
    std::fs::write(casa.join("proyectos.toml"), &registro).unwrap();
    let (activa, motivo) = puede();
    assert!(!activa, "B has demand and holds its share: {motivo:?}");
    registro.push_str(&format!("[[pausado]]\ngestion = '{}'\n", b.display()));
    std::fs::write(casa.join("proyectos.toml"), &registro).unwrap();
    let (pausada, motivo) = puede();
    assert!(pausada, "{motivo:?}");
}
