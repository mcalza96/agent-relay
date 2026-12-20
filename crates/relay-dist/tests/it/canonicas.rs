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

#[test]
fn the_launcher_check_demands_exactly_what_install_writes() {
    // 2026-12-14: the launcher kept its own copy of the entries and
    // demanded `.claude/plugin/hook.test.js`, which install never writes,
    // so every consumer launch was refused.
    let d = adapters();
    let marcada = d.path().join("opencode");
    std::fs::write(marcada.join("hook.js"), "H = 1\n").expect("hook");
    std::fs::write(marcada.join("hook.test.js"), "T = 1\n").expect("test");
    std::fs::write(marcada.join("guard.test.js"), "T = 1\n").expect("test");
    let mapa = canonicas::entradas(d.path());
    assert!(
        !mapa
            .keys()
            .any(|k| k.ends_with(".test.js") || k.ends_with("/hook.js")),
        "tests and hook.js never ship: {mapa:?}"
    );
    assert_eq!(mapa, relay_dist::entradas::entries(d.path(), d.path()));
}
