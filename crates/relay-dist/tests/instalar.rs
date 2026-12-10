//! `dist install` parity with `scripts/dist/install.py` (RUST-92B-INSTALL).
//!
//! The subjects lived in one Python module with no surviving tests (the
//! owner deleted every Python test in #1334), so each test below asserts
//! the expected result directly: entry contents, the install decision,
//! binary mode, gate presets.

#![allow(clippy::expect_used)]

use relay_dist::entradas::{self, Modo};
use relay_dist::{instalar, presets};
use std::path::{Path, PathBuf};

fn proyecto() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn adapters_vacios() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn modulos() -> Vec<&'static str> {
    entradas::ENTRADAS.to_vec()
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
        auto: false,
        pyz: None,
        modulos: &["inbox", "focus", "archivar", "gestion"],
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
fn auto_solo_lo_autoriza_la_ruta_listada() {
    let project = Path::new("/proj");
    assert!(instalar::modo_auto_hospedado(project, "/proj"));
    assert!(instalar::modo_auto_hospedado(project, "otro, /proj "));
    assert!(!instalar::modo_auto_hospedado(project, "true"));
    assert!(!instalar::modo_auto_hospedado(project, ""));
    assert!(!instalar::modo_auto_hospedado(project, "/otro"));
    // E4 D-8: la letra de unidad no parte la ruta.
    assert!(instalar::modo_auto_hospedado(
        Path::new("C:/proj"),
        "C:/proj"
    ));
}

#[test]
fn stubs_de_codigo_cargan_la_skill_y_los_de_binario_ejecutan_el_pyz() {
    let adapters = adapters_vacios();
    let codigo = entradas::entries(Modo::Codigo, adapters.path(), adapters.path(), &modulos());
    let binario = entradas::entries(Modo::Binario, adapters.path(), adapters.path(), &modulos());
    let stub = &codigo["scripts/inbox.py"];
    assert!(stub.contains("runpy"), "{stub}");
    assert!(!stub.contains("{name}"), "{stub}");
    assert!(!stub.contains("scripts/inbox.py"));
    let pyz = &binario["scripts/inbox.py"];
    assert!(pyz.contains("relay.pyz"), "{pyz}");
    assert!(pyz.contains("relay init"), "{pyz}");
    for nombre in ["inbox", "focus", "archivar", "gestion"] {
        let clave = format!("scripts/{nombre}.py");
        assert!(codigo.contains_key(&clave), "{clave}");
        assert!(binario.contains_key(&clave), "{clave}");
    }
    assert_eq!(codigo["AGENTS.md"], entradas::PUNTERO);
    assert!(codigo[".opencode/plugin/agent-relay.js"].contains("export default"));
}

#[test]
fn plugins_son_solo_lo_de_opencode() {
    let adapters = adapters_vacios();
    let plugins =
        entradas::entradas_plugins(Modo::Codigo, adapters.path(), adapters.path(), &modulos());
    assert!(!plugins.keys().any(|k| k.starts_with("scripts/")));
    assert!(plugins.contains_key(".opencode/lib/scrum.js"));
    assert!(plugins.contains_key(".opencode/plugin/guard.js"));
    assert!(plugins.contains_key(".opencode/plugin/inbox.js"));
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
    assert!(mapa.contains_key(".opencode/lib/scrum.js"));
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
    assert!(project.join("scripts/inbox.py").is_file());
    assert!(project.join(".opencode/lib/scrum.js").is_file());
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
    std::fs::write(tmp.path().join("scripts/inbox.py"), "ajeno\n").expect("toca");
    p.check = true;
    let marcado = instalar::instalar(&p).expect("check");
    assert_eq!(marcado.errores, vec!["scripts/inbox.py".to_string()]);
    p.check = false;
    let sin_reemplazo = instalar::instalar(&p).expect("sin replace");
    assert_eq!(sin_reemplazo.errores, vec!["scripts/inbox.py".to_string()]);
    p.replace = true;
    let reescrito = instalar::instalar(&p).expect("replace");
    assert!(reescrito.errores.is_empty());
    let texto = std::fs::read_to_string(tmp.path().join("scripts/inbox.py")).expect("lee");
    assert!(texto.contains("runpy"), "{texto}");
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
    let stub = std::fs::read_to_string(tmp.path().join("scripts/inbox.py")).expect("lee");
    assert!(stub.contains("relay.pyz"), "{stub}");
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

#[test]
fn auto_no_exige_las_fuentes() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let mut p = parametros(tmp.path(), tmp.path(), adapters.path(), Modo::Codigo);
    p.auto = true;
    let hecho = instalar::instalar(&p).expect("instala");
    assert!(hecho.errores.is_empty(), "{:?}", hecho.errores);
    assert!(!tmp.path().join("scripts/inbox.py").exists());
    assert!(tmp.path().join(".opencode/lib/scrum.js").is_file());
}

#[test]
fn fija_modo_binario_declara_reemplaza_e_ignora() {
    let tmp = proyecto();
    entradas::fija_modo_binario(tmp.path()).expect("declara");
    let texto = std::fs::read_to_string(tmp.path().join(".agent-relay/local.toml")).expect("lee");
    assert_eq!(texto, "relay = \"binario\"\n");
    std::fs::write(
        tmp.path().join(".agent-relay/local.toml"),
        "# previo\nrelay = \"codigo\"\n",
    )
    .expect("cambia");
    entradas::fija_modo_binario(tmp.path()).expect("reemplaza");
    let texto = std::fs::read_to_string(tmp.path().join(".agent-relay/local.toml")).expect("lee");
    assert_eq!(texto, "# previo\nrelay = \"binario\"\n");
    std::fs::write(tmp.path().join(".gitignore"), "target\n").expect("gitignore");
    entradas::fija_modo_binario(tmp.path()).expect("ignora");
    let gitignore = std::fs::read_to_string(tmp.path().join(".gitignore")).expect("lee");
    assert!(gitignore.contains("relay.pyz"), "{gitignore}");
}

#[test]
fn humo_y_ecosistemas_cubren_los_cuatro_presets() {
    presets::validar_humo().expect("humo");
    let tmp = proyecto();
    assert_eq!(presets::detectar_ecosistema(tmp.path()), None);
    std::fs::write(tmp.path().join("go.mod"), "module x\n").expect("go");
    assert_eq!(
        presets::detectar_ecosistema(tmp.path()).as_deref(),
        Some("go")
    );
    std::fs::remove_file(tmp.path().join("go.mod")).expect("rm");
    std::fs::write(tmp.path().join("pyproject.toml"), "[tool]\n").expect("py");
    assert_eq!(
        presets::detectar_ecosistema(tmp.path()).as_deref(),
        Some("unittest")
    );
    std::fs::write(tmp.path().join("pyproject.toml"), "[tool.pytest]\n").expect("pytest");
    assert_eq!(
        presets::detectar_ecosistema(tmp.path()).as_deref(),
        Some("pytest")
    );
    std::fs::remove_file(tmp.path().join("pyproject.toml")).expect("rm");
    std::fs::write(
        tmp.path().join("package.json"),
        "{\"devDependencies\":{\"vitest\":\"1\"}}",
    )
    .expect("vitest");
    assert_eq!(
        presets::detectar_ecosistema(tmp.path()).as_deref(),
        Some("vitest")
    );
}

#[test]
fn preset_lee_la_plantilla_y_falla_con_ecosistema_raro() {
    let tmp = proyecto();
    let plantillas = tmp.path().join("plantillas");
    std::fs::create_dir_all(&plantillas).expect("mkdir");
    std::fs::write(plantillas.join("go.toml"), "gate = \"go\"\n").expect("go");
    let (nombre, texto) = presets::preset_texto("go", &plantillas).expect("go");
    assert_eq!(nombre, "go");
    assert_eq!(texto, "gate = \"go\"\n");
    assert!(presets::preset_texto("raro", &plantillas).is_err());
}

#[test]
fn atender_sirve_las_cuatro_ops() {
    let tmp = proyecto();
    let adapters = adapters_vacios();
    let carga = serde_json::json!({
        "op": "dist.entries",
        "modo": "codigo",
        "adapters_dir": adapters.path().to_string_lossy(),
        "modulos": ["inbox"],
    });
    let respuesta = instalar::atender(&carga).expect("entries");
    assert!(respuesta["entries"]["scripts/inbox.py"]
        .as_str()
        .expect("stub")
        .contains("runpy"));
    let carga = serde_json::json!({
        "op": "dist.install",
        "project": tmp.path().to_string_lossy(),
        "gestion": tmp.path().to_string_lossy(),
        "adapters_dir": adapters.path().to_string_lossy(),
        "modo": "codigo",
        "check": true,
        "modulos": ["inbox"],
    });
    let respuesta = instalar::atender(&carga).expect("install");
    assert!(respuesta["errores"]
        .as_array()
        .expect("errores")
        .iter()
        .any(|e| e == "scripts/inbox.py"));
    let carga = serde_json::json!({
        "op": "dist.fija_modo",
        "project": tmp.path().to_string_lossy(),
    });
    assert!(instalar::atender(&carga).expect("fija")["ok"] == true);
    let carga = serde_json::json!({
        "op": "dist.preset",
        "project": tmp.path().to_string_lossy(),
        "plantillas": tmp.path().to_string_lossy(),
    });
    let respuesta = instalar::atender(&carga).expect("preset");
    assert_eq!(respuesta["nombre"], "sin ecosistema");
    assert!(instalar::atender(&serde_json::json!({"op": "dist.rara"})).is_err());
}

#[test]
fn atender_lee_claves_nuevas_y_viejas() {
    let adapters = adapters_vacios();
    let nueva = serde_json::json!({
        "op": "dist.entries",
        "modo": "codigo",
        "dir_adapters": adapters.path().to_string_lossy(),
        "modulos": ["inbox"],
    });
    let vieja = serde_json::json!({
        "op": "dist.entries",
        "modo": "codigo",
        "adapters_dir": adapters.path().to_string_lossy(),
        "modulos": ["inbox"],
    });
    assert_eq!(
        instalar::atender(&nueva).expect("claves nuevas"),
        instalar::atender(&vieja).expect("claves viejas")
    );
}

#[test]
fn entradas_codigo_y_binario_fijan_la_paridad() {
    // Nombre fijo: el prefijo del módulo sale de la carpeta de adapters y el
    // snapshot debe ser determinista.
    let base = proyecto();
    let adapters = base.path().join("adapters");
    std::fs::create_dir_all(&adapters).expect("mkdir");
    let mapa = entradas::entries(Modo::Codigo, &adapters, &adapters, &modulos());
    insta::assert_debug_snapshot!("entradas_codigo", mapa);
    let mapa = entradas::entries(Modo::Binario, &adapters, &adapters, &modulos());
    insta::assert_debug_snapshot!("entradas_binario", mapa);
}
