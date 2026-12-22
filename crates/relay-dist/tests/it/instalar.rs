//! `dist install` parity with `scripts/dist/install.py` (RUST-92B-INSTALL).
//!
//! The subjects lived in one Python module with no surviving tests (the
//! owner deleted every Python test in #1334), so each test below asserts
//! the expected result directly: entry contents, the install decision,
//! binary mode.

#![allow(clippy::expect_used)]

use relay_dist::entradas::{self, Modo};
use relay_dist::instalar;
use std::path::{Path, PathBuf};

fn proyecto() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn adapters_vacios() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn parametros<'a>(
    project: &'a Path,
    gestion: &'a Path,
    adapters: &'a Path,
    modo: Modo,
) -> instalar::Parametros<'a> {
    instalar::Parametros {
        project,
        gestion,
        adapters_dir: adapters,
        adapters_base: adapters,
        modo,
        check: false,
        replace: false,
        pyz: None,
    }
}

#[test]
fn modo_sale_de_la_clave_y_el_typo_es_error() {
    assert_eq!(entradas::modo_de(None).expect("codigo"), Modo::Codigo);
    assert_eq!(
        entradas::modo_de(Some("codigo")).expect("codigo"),
        Modo::Codigo
    );
    assert_eq!(
        entradas::modo_de(Some("binario")).expect("binario"),
        Modo::Binario
    );
    assert_eq!(
        entradas::modo_de(Some("rel/relay.pyz")).expect("pyz"),
        Modo::Binario
    );
    assert!(entradas::modo_de(Some("binaro")).is_err());
}

#[test]
fn ruta_binario_solo_vive_en_modo_binario() {
    let repo = Path::new("/proj");
    assert_eq!(entradas::ruta_binario(repo, None), None);
    assert_eq!(entradas::ruta_binario(repo, Some("codigo")), None);
    assert_eq!(
        entradas::ruta_binario(repo, Some("binario")),
        Some(PathBuf::from("/proj/relay.pyz"))
    );
    assert_eq!(
        entradas::ruta_binario(repo, Some("dist/otro.pyz")),
        Some(PathBuf::from("/proj/dist/otro.pyz"))
    );
    assert_eq!(
        entradas::ruta_binario(repo, Some("/abs/relay.pyz")),
        Some(PathBuf::from("/abs/relay.pyz"))
    );
}

#[test]
fn plugins_son_solo_lo_de_opencode() {
    let adapters = adapters_vacios();
    let plugins = entradas::entries(adapters.path(), adapters.path());
    assert!(!plugins.keys().any(|k| k.starts_with("scripts/")));
    assert!(plugins.contains_key(".opencode/lib/relay.js"));
    assert!(plugins.contains_key(".opencode/plugin/guard.js"));
    assert!(plugins.contains_key(".opencode/plugin/inbox.js"));
    assert_eq!(plugins["AGENTS.md"], entradas::PUNTERO);
    assert!(plugins[".opencode/plugin/agent-relay.js"].contains("export default"));
}

#[test]
fn enganches_salen_del_arbol_y_nunca_del_hook_ni_del_test() {
    let base = proyecto();
    let adapters = base.path().join("misadapters");
    let carpeta = adapters.join("opencode");
    std::fs::create_dir_all(&carpeta).expect("mkdir");
    std::fs::write(carpeta.join("adapter.toml"), "variables_sesion = []\n").expect("mark");
    std::fs::write(carpeta.join("guard.js"), "G = 1\n").expect("guard");
    std::fs::write(carpeta.join("hook.js"), "H = 1\n").expect("hook");
    std::fs::write(carpeta.join("guard.test.js"), "T = 1\n").expect("test");
    let muda = adapters.join("mudo");
    std::fs::create_dir_all(&muda).expect("mkdir");
    std::fs::write(muda.join("harness.py"), "H = 1\n").expect("old mark");
    std::fs::write(muda.join("guard.js"), "G = 1\n").expect("guard");
    let mapa = entradas::entradas_enganches(&adapters, &adapters);
    assert!(mapa.contains_key(".opencode/lib/relay.js"));
    let stub = &mapa[".opencode/plugin/guard.js"];
    assert!(stub.contains("misadapters/opencode/guard.js"), "{stub}");
    assert!(!mapa.keys().any(|k| k.contains("hook")));
    assert!(!mapa.keys().any(|k| k.contains(".test.")));
    assert!(
        !mapa.keys().any(|k| k.starts_with(".mudo/")),
        "a harness.py without adapter.toml ships nothing: {mapa:?}"
    );
}

#[test]
fn instalar_escribe_y_verifica_en_dos_pasadas() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let project = tmp.path();
    let mut p = parametros(project, project, adapters.path(), Modo::Codigo);
    let hecho = instalar::instalar(&p).expect("instala");
    assert!(hecho.errores.is_empty(), "{:?}", hecho.errores);
    assert!(!hecho.escritos.is_empty());
    assert!(!project.join("scripts/inbox.py").exists());
    assert!(project.join(".opencode/lib/relay.js").is_file());
    p.check = true;
    let re = instalar::instalar(&p).expect("verifica");
    assert!(re.errores.is_empty(), "{:?}", re.errores);
    assert!(re.escritos.is_empty());
    assert!(instalar::informe(&re, true).contains("verificadas"));
}

#[test]
fn instalar_es_idempotente() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Codigo);
    instalar::instalar(&p).expect("primera");
    let segunda = instalar::instalar(&p).expect("segunda");
    assert!(segunda.errores.is_empty());
    assert!(segunda.escritos.is_empty());
}

/// NOMBRE-2-ENV migration: a JS loader written by an older `relay install`
/// (carrying the old `SCRUM_SKILL` name) is rewritten with the new name,
/// and a second install leaves it byte-identical.
#[test]
fn instalar_reescribe_el_loader_con_el_nombre_viejo() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let loader = tmp.path().join(".opencode/lib/relay.js");
    std::fs::create_dir_all(loader.parent().expect("parent")).expect("mkdir");
    let viejo = entradas::JS_LOADER.replace("AGENT_RELAY_SKILL", "SCRUM_SKILL");
    assert!(
        viejo.contains("SCRUM_SKILL"),
        "fixture carries the old name"
    );
    std::fs::write(&loader, &viejo).expect("fixture");
    let p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Codigo);
    let hecho = instalar::instalar(&p).expect("instala");
    assert!(hecho.errores.is_empty(), "{:?}", hecho.errores);
    assert!(
        hecho.escritos.iter().any(|e| e == ".opencode/lib/relay.js"),
        "loader rewritten: {:?}",
        hecho.escritos
    );
    let texto = std::fs::read_to_string(&loader).expect("lee");
    assert!(texto.contains("AGENT_RELAY_SKILL"), "{texto}");
    assert!(!texto.contains("SCRUM_SKILL"), "{texto}");
    let segunda = instalar::instalar(&p).expect("segunda");
    assert!(segunda.errores.is_empty(), "{:?}", segunda.errores);
    assert!(
        !segunda
            .escritos
            .iter()
            .any(|e| e == ".opencode/lib/relay.js"),
        "idempotent: {:?}",
        segunda.escritos
    );
    assert_eq!(std::fs::read_to_string(&loader).expect("lee"), texto);
}

#[test]
fn check_sin_instalar_reporta_todo() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let mut p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Codigo);
    p.check = true;
    let hecho = instalar::instalar(&p).expect("check");
    assert!(!hecho.errores.is_empty());
    assert!(!tmp.path().join("scripts/inbox.py").exists());
}

#[test]
fn tocado_sin_replace_es_error_y_con_replace_se_reescribe() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let mut p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Codigo);
    instalar::instalar(&p).expect("instala");
    let tocado = tmp.path().join(".opencode/plugin/guard.js");
    std::fs::write(&tocado, "ajeno\n").expect("toca");
    p.check = true;
    let marcado = instalar::instalar(&p).expect("check");
    assert_eq!(
        marcado.errores,
        vec![".opencode/plugin/guard.js".to_string()]
    );
    p.check = false;
    let sin_reemplazo = instalar::instalar(&p).expect("sin replace");
    assert_eq!(
        sin_reemplazo.errores,
        vec![".opencode/plugin/guard.js".to_string()]
    );
    p.replace = true;
    let reescrito = instalar::instalar(&p).expect("replace");
    assert!(reescrito.errores.is_empty());
    let texto = std::fs::read_to_string(&tocado).expect("lee");
    assert!(
        texto.contains("load(") || texto.contains("Generado por relay install"),
        "{texto}"
    );
    assert!(!tmp.path().join("scripts/inbox.py").exists());
}

#[test]
fn el_consumidor_es_dueno_del_puntero() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    std::fs::write(tmp.path().join("AGENTS.md"), "# mío\n").expect("mio");
    let mut p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Codigo);
    p.check = true;
    let previo = instalar::instalar(&p).expect("check");
    assert!(previo.errores.contains(&"AGENTS.md".to_string()));
    p.check = false;
    instalar::instalar(&p).expect("instala");
    let texto = std::fs::read_to_string(tmp.path().join("AGENTS.md")).expect("lee");
    assert!(texto.starts_with("# mío\n"));
    assert!(texto.contains(entradas::PUNTERO.trim()));
}

#[test]
fn binario_exige_el_pyz() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let mut p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Binario);
    let sin_pyz = instalar::instalar(&p).expect("instala");
    assert!(sin_pyz
        .errores
        .iter()
        .any(|e| e.contains("falta: instala con el pyz")));
    let pyz = tmp.path().join("relay.pyz");
    std::fs::write(&pyz, "PYZ").expect("pyz");
    p.pyz = Some(&pyz);
    let con_pyz = instalar::instalar(&p).expect("instala");
    assert!(!con_pyz.errores.iter().any(|e| e.contains("relay.pyz")));
    assert!(!tmp.path().join("scripts/inbox.py").exists());
}

#[test]
fn legado_solo_sale_con_replace() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let legado = tmp.path().join(".opencode/lib/gestion.js");
    std::fs::create_dir_all(legado.parent().expect("padre")).expect("mkdir");
    std::fs::write(&legado, "viejo\n").expect("legado");
    let mut p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Codigo);
    let marcado = instalar::instalar(&p).expect("instala");
    assert!(marcado
        .errores
        .contains(&".opencode/lib/gestion.js".to_string()));
    assert!(legado.exists());
    p.replace = true;
    let limpio = instalar::instalar(&p).expect("replace");
    assert!(!limpio
        .errores
        .contains(&".opencode/lib/gestion.js".to_string()));
    assert!(!legado.exists());
}

#[test]
fn el_install_reemplaza_el_juego_del_loader_viejo_y_borra_el_generado() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let escribir = |rel: &str, texto: &str| {
        let ruta = tmp.path().join(rel);
        std::fs::create_dir_all(ruta.parent().expect("padre")).expect("mkdir");
        std::fs::write(&ruta, texto).expect("escribe");
    };
    let loader_viejo = entradas::ruta_loader_vieja(".opencode/lib/relay.js").expect("loader");
    let import_viejo = format!("../lib/{}", entradas::LOADER_VIEJO);
    let skill_vieja = format!("skills/{}", relay_dist::skill::SKILL_NAME_VIEJA);
    for (rel, contenido) in entradas::entries(adapters.path(), adapters.path()) {
        if let Some(vieja) = entradas::ruta_loader_vieja(&rel) {
            let texto = contenido.replace("skills/agent-relay", &skill_vieja);
            escribir(&vieja, &texto);
        } else {
            escribir(&rel, &contenido.replace("../lib/relay.js", &import_viejo));
        }
    }
    let p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Codigo);
    let hecho = instalar::instalar(&p).expect("instala");
    assert!(!tmp.path().join(&loader_viejo).exists());
    assert!(tmp.path().join(".opencode/lib/relay.js").exists());
    assert!(hecho.escritos.contains(&loader_viejo), "{hecho:?}");
    let stub = std::fs::read_to_string(tmp.path().join(".opencode/plugin/guard.js")).expect("stub");
    assert!(stub.contains("../lib/relay.js"), "{stub}");

    // A hand-edited old loader is left in place and said so.
    escribir(&loader_viejo, "// mío\n");
    let hecho = instalar::instalar(&p).expect("reinstala");
    assert!(tmp.path().join(&loader_viejo).exists());
    assert!(
        hecho.warnings.iter().any(|w| w.contains(&loader_viejo)),
        "{hecho:?}"
    );
}

/// SETUP-GUIADO point 7: a hand-edited stub install kept (no generated
/// mark, so it is an error entry and stays) still imports the old
/// loader; deleting that loader would break its plugin, so both stay
/// and the report names both files.
#[test]
fn stub_editado_que_importa_el_loader_viejo_lo_conserva() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let escribir = |rel: &str, texto: &str| {
        let ruta = tmp.path().join(rel);
        std::fs::create_dir_all(ruta.parent().expect("padre")).expect("mkdir");
        std::fs::write(&ruta, texto).expect("escribe");
    };
    let loader_viejo = entradas::ruta_loader_vieja(".opencode/lib/relay.js").expect("loader");
    let import_viejo = format!("../lib/{}", entradas::LOADER_VIEJO);
    let skill_vieja = format!("skills/{}", relay_dist::skill::SKILL_NAME_VIEJA);
    let carga_vieja = entradas::JS_LOADER.replace("skills/agent-relay", &skill_vieja);
    escribir(&loader_viejo, &carga_vieja);
    let stub_mio = format!("// mío\nimport {{ load }} from \"{import_viejo}\";\nload(\"x\");\n");
    escribir(".opencode/plugin/guard.js", &stub_mio);
    let p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Codigo);
    let hecho = instalar::instalar(&p).expect("instala");
    assert!(
        tmp.path().join(&loader_viejo).is_file(),
        "loader kept: {hecho:?}"
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(".opencode/plugin/guard.js")).expect("stub"),
        stub_mio
    );
    assert!(
        !hecho.escritos.contains(&loader_viejo),
        "loader not written/deleted: {hecho:?}"
    );
    assert!(
        hecho.warnings.iter().any(|w| w.contains(&loader_viejo)
            && w.contains("guard.js")
            && w.contains("was kept because")),
        "warning names both files, in English: {hecho:?}"
    );
    let informe = instalar::informe(&hecho, false);
    assert!(informe.contains(&loader_viejo), "{informe}");
    assert!(informe.contains("guard.js"), "{informe}");
    assert!(hecho
        .errores
        .contains(&".opencode/plugin/guard.js".to_string()));
}

#[test]
fn replicas_en_la_gestion_son_error() {
    let tmp = proyecto();
    let gestion = tempfile::tempdir().expect("gestion");
    let adapters = adapters_vacios();
    let nombre = adapters
        .path()
        .file_name()
        .expect("nombre")
        .to_string_lossy()
        .into_owned();
    let copia = gestion.path().join(&nombre).join("x");
    std::fs::create_dir_all(&copia).expect("mkdir");
    std::fs::write(copia.join("f.js"), "R\n").expect("replica");
    let p = parametros(tmp.path(), gestion.path(), adapters.path(), Modo::Codigo);
    let hecho = instalar::instalar(&p).expect("instala");
    assert!(
        hecho.errores.iter().any(|e| e.ends_with("f.js")),
        "{:?}",
        hecho.errores
    );
}
