//! RESOURCES-SLOTS: `[resources.heavy]` puts one shim per program first on
//! PATH; without the section nothing changes (criterion 4).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::pesado::{heavy_env_con, SHIMS};
use relay_config::{HeavyResources, ProyectoConfig, ResourcesCfg};
use std::path::Path;

fn con_pesados(comandos: &[&str]) -> ProyectoConfig {
    let mut c = ProyectoConfig::vacia();
    c.resources = Some(ResourcesCfg {
        cache: None,
        heavy: Some(HeavyResources {
            commands: comandos.iter().map(|s| (*s).to_string()).collect(),
        }),
        build_dirs: Vec::new(),
        seed_build_dirs: None,
    });
    c
}

#[test]
fn without_heavy_nothing_changes() {
    let home = tempfile::tempdir().unwrap();
    let (env, avisos) = heavy_env_con(
        &ProyectoConfig::vacia(),
        Path::new("/r/relay"),
        home.path(),
        "/usr/bin".as_ref(),
    );
    assert!(env.is_empty() && avisos.is_empty());
    assert!(!home.path().join(SHIMS).exists());
}

#[test]
fn heavy_programs_get_a_shim_first_on_path_and_missing_ones_warn() {
    let home = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    std::fs::write(bin.path().join("cargo"), "").unwrap();
    // A program on PATH is executable; the resolver asks for the bit.
    relay_core::fs::make_executable(&bin.path().join("cargo")).unwrap();
    let path = std::env::join_paths([bin.path()]).unwrap();
    let config = con_pesados(&["cargo build", "cargo nextest run", "nopresente x"]);
    let (env, avisos) = heavy_env_con(&config, Path::new("/r/relay"), home.path(), &path);

    let nuevo = env.get("PATH").expect("PATH");
    let mut dirs = std::env::split_paths(nuevo);
    let shims = dirs.next().unwrap();
    assert!(shims.starts_with(home.path().join(SHIMS)));
    assert_eq!(dirs.next().unwrap(), bin.path());
    let texto = std::fs::read_to_string(shims.join("cargo")).unwrap();
    assert!(texto.contains("'/r/relay' recursos slot 'build|nextest run' -- '"));
    assert!(texto.contains(&bin.path().join("cargo").display().to_string()));
    assert_eq!(avisos.len(), 1);
    assert!(avisos[0].contains("nopresente"));

    // A second resolution from inside the shimmed PATH does not stack it.
    let (otra, _) = heavy_env_con(&config, Path::new("/r/relay"), home.path(), nuevo.as_ref());
    assert_eq!(otra.get("PATH"), Some(nuevo));
}
