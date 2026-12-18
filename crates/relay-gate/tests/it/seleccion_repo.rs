//! SELECCION-NATIVA: `{seleccion}` over a real repo — the touched crate
//! plus the crates that depend on it, and every crate when that reaches
//! them all.
#![allow(clippy::unwrap_used)]

use relay_config::proyecto::SeleccionCfg;
use relay_gate::seleccion::{alcance, Alcance};
use relay_git::arbol::GitCli;
use std::path::Path;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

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
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git(p, &["init", "-q"]);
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
