//! SELECCION-NATIVA: `{seleccion}` over a real repo — the touched crate
//! plus the crates that depend on it, and every crate when that reaches
//! them all.
#![allow(clippy::unwrap_used)]

use relay_config::proyecto::{ProyectoConfig, SeleccionCfg};
use relay_core::testkit::repo::git::run as git;
use relay_core::testkit::repo::Repo;
use relay_gate::seleccion::{alcance, expandir_entrega, Alcance};
use relay_git::arbol::GitCli;
use std::path::Path;

fn manifiesto(dir: &Path, nombre: &str, deps: &[&str]) {
    let d = dir.join("crates").join(nombre);
    std::fs::create_dir_all(d.join("src")).unwrap();
    let mut t = format!("[package]\nname = \"{nombre}\"\n[dev-dependencies]\n");
    for dep in deps {
        t.push_str(&format!("{dep} = {{ path = \"../{dep}\" }}\n"));
    }
    std::fs::write(d.join("Cargo.toml"), t).unwrap();
    std::fs::write(d.join("src/lib.rs"), "").unwrap();
}

fn cfg() -> SeleccionCfg {
    SeleccionCfg {
        unidades: "crates".into(),
        grafo: "cargo".into(),
        por_unidad: "-p {unidad}".into(),
        todas: "--workspace".into(),
        amplia: None,
    }
}

fn tocar(dir: &Path, nombre: &str) -> String {
    std::fs::write(dir.join("crates").join(nombre).join("src/lib.rs"), "// x\n").unwrap();
    git(dir, &["commit", "-qam", nombre]);
    git(dir, &["rev-parse", "HEAD"])
}

#[test]
fn selects_the_touched_crate_and_its_dependents_and_every_crate_from_the_root() {
    let d = Repo::new().unwrap();
    let p = d.app();
    manifiesto(p, "core", &[]);
    manifiesto(p, "log", &["core"]);
    manifiesto(p, "engine", &["log"]);
    manifiesto(p, "hoja", &[]);
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "base"]);
    let base = git(p, &["rev-parse", "HEAD"]);

    let head = tocar(p, "log");
    let esperado: std::collections::BTreeSet<String> =
        ["engine", "log"].iter().map(|s| s.to_string()).collect();
    assert_eq!(
        alcance(&cfg(), &GitCli, p, &base, &head),
        Alcance::Unidades(esperado)
    );

    // `core` reaches log and engine, not `hoja`: still a selection.
    let base = head;
    let head = tocar(p, "core");
    let alc = alcance(&cfg(), &GitCli, p, &base, &head);
    assert!(
        matches!(&alc, Alcance::Unidades(u) if !u.contains("hoja") && u.len() == 3),
        "{alc:?}"
    );

    // A change outside the units, or an unknown base: every unit.
    std::fs::write(p.join("Cargo.lock"), "x").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "lock"]);
    let lock = git(p, &["rev-parse", "HEAD"]);
    assert_eq!(alcance(&cfg(), &GitCli, p, &head, &lock), Alcance::Todas);
    assert_eq!(
        alcance(&cfg(), &GitCli, p, "no-existe", &lock),
        Alcance::Todas
    );
}

/// SELECCION-ARCHIVOS-RAIZ: a crate plus a file that shapes the workspace
/// build runs every test, at delivery too (`amplia` must not skip it); a
/// crate plus any other root file stays a selection.
#[test]
fn a_root_build_file_next_to_a_crate_selects_every_unit() {
    let d = Repo::new().unwrap();
    let p = d.app();
    manifiesto(p, "core", &[]);
    manifiesto(p, "log", &["core"]);
    manifiesto(p, "hoja", &[]);
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "base"]);
    let base = git(p, &["rev-parse", "HEAD"]);
    let with_core = |root_file: &str| {
        git(p, &["reset", "-q", "--hard", &base]);
        let file = p.join(root_file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "x\n").unwrap();
        git(p, &["add", "."]);
        tocar(p, "core")
    };

    let head = with_core("README.md");
    let selection = Alcance::Unidades(["core", "log"].map(String::from).into());
    assert_eq!(alcance(&cfg(), &GitCli, p, &base, &head), selection);

    for root_file in [
        "Cargo.lock",
        "Cargo.toml",
        "clippy.toml",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        ".config/nextest.toml",
    ] {
        let head = with_core(root_file);
        assert_eq!(
            alcance(&cfg(), &GitCli, p, &base, &head),
            Alcance::Todas,
            "{root_file}"
        );
        // Another `grafo` keeps judging only its units.
        let plain = SeleccionCfg {
            grafo: "ninguno".into(),
            ..cfg()
        };
        assert_eq!(
            alcance(&plain, &GitCli, p, &base, &head),
            Alcance::Unidades(["core".to_string()].into()),
            "{root_file}"
        );
        let config = ProyectoConfig {
            seleccion: Some(SeleccionCfg {
                amplia: Some(0.8),
                ..cfg()
            }),
            ..ProyectoConfig::default()
        };
        let env = [("GATE_BASE", &base), ("GATE_HEAD", &head)]
            .map(|(k, v)| (k.to_string(), v.clone()))
            .into();
        let steps = vec!["nextest {seleccion}".to_string()];
        assert_eq!(
            expandir_entrega(steps, &config, &GitCli, p, &env).unwrap(),
            (vec!["nextest --workspace".to_string()], None),
            "{root_file}"
        );
    }
}
