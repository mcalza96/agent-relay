//! CONFIG-CLAVES-RETIRADAS: a retired key is ignored and named; a key in no
//! list still fails. A retired value reads as its key absent.
#![allow(clippy::expect_used)]

use relay_config::proyecto::Decide;
use relay_config::retired::{RETIRED_KEYS, RETIRED_VALUES};
use relay_config::{leer, leer_estricto, retired_notice};

const LIVE: &str = "gate = \"true\"\n[topes]\ndetenido_min = 7\n[roles.dev]\nharness = \"h\"\n";

fn project(versioned: &str, local: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&dir).expect("config dir");
    std::fs::write(dir.join("proyecto.toml"), versioned).expect("proyecto.toml");
    std::fs::write(dir.join("local.toml"), local).expect("local.toml");
    tmp
}

/// `LIVE` plus `path = 1` for each of `paths`.
fn with_keys(paths: &[&str]) -> String {
    let mut table: toml::Table = LIVE.parse().expect("base");
    for path in paths {
        match path.split_once('.') {
            None => {
                table.insert((*path).to_string(), toml::Value::Integer(1));
            }
            Some((name, key)) => {
                let inner = table[name].as_table_mut().expect("declared in LIVE");
                inner.insert(key.to_string(), toml::Value::Integer(1));
            }
        }
    }
    table.to_string()
}

#[test]
fn every_retired_key_loads_as_if_absent_and_the_notice_names_it() {
    let clean = project(LIVE, "");
    assert_eq!(retired_notice(clean.path()), None);
    let expected = leer_estricto(clean.path()).expect("reads");
    let old = project(&with_keys(&RETIRED_KEYS), "");
    for read in [leer, leer_estricto] {
        let mut config = read(old.path()).expect("a retired key does not fail");
        config.ruta.clone_from(&expected.ruta);
        assert_eq!(config, expected);
    }
    let notice = retired_notice(old.path()).expect("notice");
    assert_eq!(notice.lines().count(), 1, "{notice}");
    for key in RETIRED_KEYS {
        assert!(notice.contains(key), "{key}: {notice}");
    }
}

#[test]
fn a_retired_value_loads_as_the_default_and_the_notice_names_it() {
    let clean = project(&format!("{LIVE}[revisores]\nn = 2\n"), "");
    let mut expected = leer_estricto(clean.path()).expect("reads");
    for (path, value) in RETIRED_VALUES {
        let (table, key) = path.split_once('.').expect("a key of a table");
        assert_eq!(table, "revisores");
        let old = project(
            &format!("{LIVE}[revisores]\nn = 2\n{key} = \"{value}\"\n"),
            "",
        );
        let config = leer_estricto(old.path()).expect("a retired value does not fail");
        expected.ruta.clone_from(&config.ruta);
        assert_eq!(config, expected);
        let decide = config.revisores.expect("[revisores] stays").decide;
        assert_eq!(decide, Decide::Off);
        let notice = retired_notice(old.path()).expect("notice");
        assert!(notice.contains(path) && notice.contains(value), "{notice}");
    }
    let live = project(
        &format!("{LIVE}[revisores]\ndecide = \"aprobar_fuera_de_zona\"\n"),
        "",
    );
    assert_eq!(retired_notice(live.path()), None, "a live value stays");
}

#[test]
fn a_retired_key_of_the_machine_loads_and_sets_nothing() {
    let tmp = project(LIVE, "[roles.patrulla]\nmodelo = \"m\"\n");
    let config = leer_estricto(tmp.path()).expect("local.toml still loads");
    assert!(!config.roles.contains_key("patrulla"));
    let notice = retired_notice(tmp.path()).expect("notice");
    assert!(notice.contains("local.toml: roles.patrulla"), "{notice}");
}

#[test]
fn an_unknown_key_beside_a_retired_one_still_fails() {
    for unknown in ["invented", "topes.invented"] {
        let tmp = project(&with_keys(&["compartidos", unknown]), "");
        let error = leer_estricto(tmp.path()).expect_err(unknown).to_string();
        assert!(error.contains("invented"), "{error}");
        let notice = retired_notice(tmp.path()).expect("notice");
        assert!(!notice.contains("invented"), "{notice}");
    }
}
