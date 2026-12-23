//! What `local.toml` may set over `proyecto.toml`, and where it is read from.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_config::local::con_local;
use relay_config::proyecto::{cache_env, desde_texto, desde_texto_tolerante};
use relay_config::{leer, leer_estricto};
use std::path::{Path, PathBuf};

const VERSIONED: &str = "gate = \"make gate\"\n\
    modelo_claude = \"repo\"\n\
    [entorno_dev]\nCARGO_BUILD_JOBS = \"4\"\nRUSTC_WRAPPER = \"repo\"\n\
    [estado]\ncaches = [\"target\"]\npiloto = false\n\
    [topes]\ngate_tope_s = 1\n\
    [firma]\nzonas = [\"a/**\"]\n\
    [hechos]\nf = \"mod\"\n";

const LISTED: &str = "modelo_claude = \"mine\"\n\
    [entorno_dev]\nCARGO_BUILD_JOBS = \"12\"\n\
    [estado]\npiloto = true\n\
    [gate_entorno]\nCARGO_BUILD_JOBS = \"9\"\nNEXTEST_TEST_THREADS = \"7\"\n";

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::create_dir_all(dir.join(".agent-relay")).expect("config dir");
    std::fs::write(dir.join(".agent-relay").join(name), text).expect("config file");
}

fn project(versioned: &str, local: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    write(tmp.path(), "proyecto.toml", versioned);
    write(tmp.path(), "local.toml", local);
    tmp
}

/// A worktree linked to `main` that carries only the versioned file.
fn worktree(main: &Path, versioned: &str) -> PathBuf {
    let gitdir = main.join(".git/worktrees/w");
    std::fs::create_dir_all(&gitdir).expect("gitdir");
    std::fs::write(gitdir.join("commondir"), "../..\n").expect("commondir");
    let dir = main.join("w");
    write(&dir, "proyecto.toml", versioned);
    let pointer = gitdir.to_string_lossy().replace('\\', "/");
    std::fs::write(dir.join(".git"), format!("gitdir: {pointer}\n")).expect(".git file");
    dir
}

#[test]
fn listed_keys_win_and_the_rest_of_each_table_stays() {
    let tmp = project(VERSIONED, LISTED);
    let c = leer_estricto(tmp.path()).expect("every key is listed");
    assert_eq!(c.modelo_claude.as_deref(), Some("mine"));
    assert_eq!(c.entorno_dev["CARGO_BUILD_JOBS"], "12");
    assert_eq!(c.entorno_dev["RUSTC_WRAPPER"], "repo");
    let estado = c.estado.expect("estado");
    assert_eq!(estado["piloto"], true);
    assert_eq!(estado["caches"][0], "target");
    let gate = c.gate_entorno.expect("gate_entorno");
    assert_eq!(gate.build_jobs.as_deref(), Some("9"));
    assert_eq!(gate.test_threads.as_deref(), Some("7"));
}

#[test]
fn local_toml_can_set_estado_en_sitio_over_the_versioned_file() {
    let tmp = project(VERSIONED, "[estado]\nen_sitio = true\n");
    let c = leer_estricto(tmp.path()).expect("en_sitio is a listed local key");
    let estado = c.estado.expect("estado");
    assert_eq!(estado["en_sitio"], true);
    assert_eq!(estado["piloto"], false, "the versioned pilot stays off");
    assert_eq!(estado["caches"][0], "target");
    let clean = project(VERSIONED, "");
    let c = leer_estricto(clean.path()).expect("reads");
    assert!(
        c.estado.expect("estado").get("en_sitio").is_none(),
        "without local.toml nothing turns en_sitio on"
    );
}

#[test]
fn local_toml_can_set_resources_seed_build_dirs_over_the_versioned_file() {
    let versioned_seeded =
        format!("{VERSIONED}[resources]\nbuild_dirs = [\"target\"]\nseed_build_dirs = true\n");
    let tmp = project(&versioned_seeded, "[resources]\nseed_build_dirs = false\n");
    let c = leer_estricto(tmp.path()).expect("seed_build_dirs is a listed local key");
    let resources = c.resources.expect("resources");
    assert_eq!(resources.seed_build_dirs, Some(false));
    assert!(!resources.seed_enabled());
    assert_eq!(resources.build_dirs, ["target"]);

    let clean = project(&versioned_seeded, "");
    let c = leer_estricto(clean.path()).expect("reads");
    let resources = c.resources.expect("resources");
    assert_eq!(resources.seed_build_dirs, Some(true));
    assert!(resources.seed_enabled());

    // Only in local.toml: a config read from a commit takes it via con_local.
    let versioned_unseeded = format!("{VERSIONED}[resources]\nbuild_dirs = [\"target\"]\n");
    let tmp = project(
        &versioned_unseeded,
        "[resources]\nseed_build_dirs = false\n",
    );
    let commit = desde_texto(&versioned_unseeded, Path::new("rev")).expect("reads");
    assert_eq!(
        commit
            .resources
            .as_ref()
            .expect("resources")
            .seed_build_dirs,
        None
    );
    let c = con_local(&commit, tmp.path()).expect("the listed key applies");
    let resources = c.resources.expect("resources");
    assert_eq!(resources.seed_build_dirs, Some(false));
    assert!(!resources.seed_enabled());
}

#[test]
fn a_non_boolean_local_seed_build_dirs_is_rejected_naming_the_key() {
    let versioned =
        format!("{VERSIONED}[resources]\nbuild_dirs = [\"target\"]\nseed_build_dirs = true\n");
    let tmp = project(&versioned, "[resources]\nseed_build_dirs = \"false\"\n");
    let error = leer_estricto(tmp.path())
        .expect_err("a string is not a boolean")
        .to_string();
    assert!(error.contains("seed_build_dirs"), "{error}");
}

#[test]
fn another_resources_key_in_local_toml_is_still_refused() {
    let versioned =
        format!("{VERSIONED}[resources]\nbuild_dirs = [\"target\"]\nseed_build_dirs = true\n");
    let tmp = project(&versioned, "[resources]\nbuild_dirs = []\n");
    let error = leer_estricto(tmp.path()).expect_err("build_dirs stays versioned");
    let error = error.to_string();
    assert!(
        error.contains("cannot set resources.build_dirs "),
        "{error}"
    );
    let c = leer(tmp.path()).expect("the tolerant reader goes on");
    let resources = c.resources.expect("resources");
    assert_eq!(resources.build_dirs, ["target"], "nothing changes");
    assert_eq!(resources.seed_build_dirs, Some(true));
}

#[test]
fn a_key_that_decides_a_merge_is_refused_or_ignored() {
    let clean = project(VERSIONED, "");
    let expected = leer(clean.path()).expect("reads").a_json().unwrap();
    for (local, key) in [
        ("gate = \"true\"\n", "gate"),
        ("[firma]\nzonas = []\n", "firma.zonas"),
        ("[hechos]\nf = \"other\"\n", "hechos.f"),
        ("[topes]\ngate_tope_s = 99\n", "topes.gate_tope_s"),
        ("[estado]\ncaches = []\n", "estado.caches"),
        (
            "[entorno_dev]\nRUSTC_WRAPPER = \"x\"\n",
            "entorno_dev.RUSTC_WRAPPER",
        ),
        ("[gate_entorno]\nPATH = \"/x\"\n", "gate_entorno.PATH"),
        (
            "[gate_entorno]\nGATE_BASE = \"x\"\n",
            "gate_entorno.GATE_BASE",
        ),
        (
            "[resources.cache.env]\nGATE_BASE = \"x\"\n",
            "resources.cache.env.GATE_BASE",
        ),
        (
            "[resources.cache.env]\nHOME = \"/x\"\n",
            "resources.cache.env.HOME",
        ),
    ] {
        let tmp = project(VERSIONED, local);
        let error = leer_estricto(tmp.path()).expect_err(key).to_string();
        assert!(error.contains(&format!("cannot set {key} ")), "{error}");
        let tolerant = leer(tmp.path()).expect("the tolerant reader goes on");
        assert_eq!(
            tolerant.a_json().unwrap(),
            expected,
            "{key} changes nothing"
        );
    }
}

#[test]
fn a_key_only_the_local_file_declares_still_reads() {
    let tmp = project(VERSIONED, "gestion = \"/g\"\n");
    let c = leer_estricto(tmp.path()).expect("install data");
    assert_eq!(c.gestion.as_deref(), Some("/g"));
}

#[test]
fn the_versioned_file_cannot_carry_the_gate_env() {
    let text = "gate = \"x\"\n[gate_entorno]\nCARGO_BUILD_JOBS = \"9\"\n";
    let origin = Path::new("rev:proyecto.toml");
    let error = desde_texto(text, origin)
        .expect_err("local only")
        .to_string();
    assert!(error.contains("gate_entorno"), "{error}");
    let c = desde_texto_tolerante(text, origin).expect("goes on without it");
    assert_eq!(c.gate_entorno, None);
    let tmp = project(text, "");
    assert!(leer_estricto(tmp.path()).is_err());
    assert_eq!(leer(tmp.path()).unwrap().gate_entorno, None);
}

#[test]
fn a_linked_worktree_inherits_the_listed_keys_and_nothing_else() {
    let main = project(
        VERSIONED,
        &format!("gate = \"true\"\ngestion = \"/g\"\n{LISTED}"),
    );
    let w = worktree(main.path(), VERSIONED);
    let c = leer_estricto(&w).expect("the main checkout's mistake is not the worktree's");
    assert_eq!(c.modelo_claude.as_deref(), Some("mine"));
    assert_eq!(c.gate_entorno, leer(main.path()).unwrap().gate_entorno);
    assert_eq!(c.gestion, None, "install data has its own resolver");
    assert_eq!(c.gate, leer(project(VERSIONED, "").path()).unwrap().gate);
    // Its own file rules, as it does for the gestion.
    write(&w, "local.toml", "modelo_claude = \"own\"\n");
    let c = leer(&w).expect("reads");
    assert_eq!(c.modelo_claude.as_deref(), Some("own"));
    assert_eq!(c.gate_entorno, None);
}

#[test]
fn one_project_never_sees_the_settings_of_another() {
    let _one = project(VERSIONED, LISTED);
    let other = project(VERSIONED, "");
    let w = worktree(other.path(), VERSIONED);
    let commit = desde_texto(VERSIONED, Path::new("rev")).unwrap();
    assert_eq!(con_local(&commit, other.path()).unwrap(), commit);
    for dir in [other.path(), &w] {
        let c = leer(dir).expect("reads");
        assert_eq!(c.modelo_claude.as_deref(), Some("repo"));
        assert_eq!(c.gate_entorno, None);
    }
}

#[test]
fn the_cache_dir_is_the_same_from_checkout_worktree_and_commit() {
    let requires = if cfg!(windows) { "cmd" } else { "sh" };
    let base = format!(
        "[resources.cache]\nrequires = \"{requires}\"\n\
         env = {{ WRAPPER = \"w\", STORE = \"{{dir}}\", SIZE = \"10G\" }}\n"
    );
    let with_dir = format!("{base}dir = \"/never/this/one\"\n");
    for versioned in [&base, &with_dir] {
        let store = tempfile::tempdir().unwrap();
        let dir = store.path().join("cache");
        let local = format!(
            "[resources.cache]\ndir = '{}'\nenv = {{ SIZE = \"50G\" }}\n",
            dir.display()
        );
        let main = project(versioned, &local);
        let w = worktree(main.path(), versioned);
        let commit = desde_texto(versioned, Path::new("rev")).expect("dir is optional");
        for c in [
            leer(main.path()).unwrap(),
            leer(&w).unwrap(),
            con_local(&commit, main.path()).unwrap(),
            con_local(&commit, &w).unwrap(),
        ] {
            let cache = c.resources.as_ref().unwrap().cache.as_ref().unwrap();
            assert_eq!(cache.requires.as_deref(), Some(requires));
            let (env, warnings) = cache_env(&c);
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(env["STORE"], dir.display().to_string());
            assert_eq!(env["WRAPPER"], "w");
            assert_eq!(env["SIZE"], "50G");
        }
    }
    // Nobody sets the dir: no env, one warning, the build goes on.
    let (env, warnings) = cache_env(&desde_texto(&base, Path::new("rev")).unwrap());
    assert!(env.is_empty());
    assert_eq!(warnings.len(), 1);
}

#[test]
fn con_local_leaves_what_the_commit_decides() {
    let main = project("", &format!("gate = \"true\"\n{LISTED}"));
    let commit = desde_texto(VERSIONED, Path::new("rev")).unwrap();
    let mut c = con_local(&commit, main.path()).unwrap();
    assert_eq!(c.modelo_claude.as_deref(), Some("mine"));
    c.modelo_claude = commit.modelo_claude.clone();
    c.entorno_dev = commit.entorno_dev.clone();
    c.estado = commit.estado.clone();
    c.gate_entorno = None;
    assert_eq!(c, commit, "only the listed keys changed");
}
