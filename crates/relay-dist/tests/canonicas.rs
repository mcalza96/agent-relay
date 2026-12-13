//! The adapter mark for the canonical entries (ADAPTER-MARCA-TOML): only
//! adapters carrying `adapter.toml` ship hooks. A `harness.py` without the
//! mark ships nothing.

#![allow(clippy::expect_used)]

use relay_dist::canonicas;

fn adapters() -> tempfile::TempDir {
    let d = tempfile::tempdir().expect("tempdir");
    let marcada = d.path().join("opencode");
    std::fs::create_dir_all(&marcada).expect("mkdir");
    std::fs::write(marcada.join("adapter.toml"), "variables_sesion = []\n").expect("mark");
    std::fs::write(marcada.join("guard.js"), "G = 1\n").expect("guard");
    let muda = d.path().join("mudo");
    std::fs::create_dir_all(&muda).expect("mkdir");
    std::fs::write(muda.join("harness.py"), "H = 1\n").expect("old mark");
    std::fs::write(muda.join("guard.js"), "G = 1\n").expect("guard");
    d
}

#[test]
fn only_marked_adapters_ship_hooks() {
    let d = adapters();
    let mapa = canonicas::entradas(d.path());
    assert!(
        !mapa.keys().any(|k| k.starts_with("scripts/")),
        "freshness never requires Python shortcuts: {mapa:?}"
    );
    assert!(mapa.contains_key(".opencode/plugin/guard.js"), "{mapa:?}");
    assert!(
        !mapa.keys().any(|k| k.starts_with(".mudo/")),
        "a harness.py without adapter.toml ships nothing: {mapa:?}"
    );
}
