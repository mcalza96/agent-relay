//! Paridad con Python: `relay config show --json` es el dict de hoy.
//!
//! La esperada (`config_esperada.json`) es el snapshot capturado con (sin
//! parcial heredado: la fixture no trae `umbrales.json`, igual que el repo):
//!
//! ```sh
//! python3 -c "import sys; sys.path.insert(0, 'scripts');
//! from core import receipt_contract as c, thresholds as u;
//! d = c.leer('.');
//! d['topes'] = {**u.POR_DEFECTO, **d.get('topes', {})};
//! import json; print(json.dumps(d, indent=2, sort_keys=True))" \
//!   > crates/relay-config/tests/fixtures/config_esperada.json
//! ```
#![allow(clippy::expect_used)]

use std::path::PathBuf;

fn raiz_fixture() -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", "proyecto"]
        .iter()
        .collect()
}

fn leer_fixture() -> relay_config::ProyectoConfig {
    relay_config::leer(&raiz_fixture()).expect("la fixture se lee")
}

#[test]
fn mostrar_igual_al_dict_python() {
    let config = leer_fixture();
    let salida: serde_json::Value = serde_json::to_value(&config).expect("la config serializa");
    let ruta: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests",
        "fixtures",
        "config_esperada.json",
    ]
    .iter()
    .collect();
    let texto = std::fs::read_to_string(&ruta).expect("existe config_esperada.json");
    let esperada: serde_json::Value =
        serde_json::from_str(&texto).expect("la esperada es JSON valido");
    assert_eq!(salida, esperada, "mostrar --json difiere del dict Python");
}

#[test]
fn campo_desconocido_falla_al_leer() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&dir).expect("carpeta .agent-relay");
    std::fs::write(dir.join("proyecto.toml"), "campo_raro = 1\n").expect("fixture");
    let error = relay_config::leer_estricto(tmp.path()).expect_err("lo desconocido falla");
    assert!(error.to_string().contains("campo_raro"), "{error}");
}

#[test]
fn the_retired_relay_key_still_loads() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&dir).expect("carpeta .agent-relay");
    std::fs::write(
        dir.join("proyecto.toml"),
        "relay = \"codigo\"\nreleases = \"acme/app\"\n",
    )
    .expect("fixture");
    let config = relay_config::leer_estricto(tmp.path()).expect("the retired key is ignored");
    assert_eq!(config.releases.as_deref(), Some("acme/app"));
}

#[test]
fn la_clave_retirada_autoriza_files_se_ignora() {
    // Un config viejo con la clave retirada sigue cargando y la clave
    // desaparece; cualquier otra acción desconocida sigue fallando.
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&dir).expect("carpeta .agent-relay");
    std::fs::write(
        dir.join("proyecto.toml"),
        "[roles.tecnica]\nacciones = [\"mergear\", \"autoriza:files\"]\n",
    )
    .expect("fixture");
    let config = relay_config::leer(tmp.path()).expect("la clave retirada se ignora");
    let roles = config.roles_vigentes();
    let acciones = &roles.get("tecnica").expect("rol tecnica").acciones;
    assert!(
        !acciones.iter().any(|a| a == "autoriza:files"),
        "{acciones:?}"
    );
    assert!(!relay_config::puede(&roles, "claude", "autoriza:files"));
    std::fs::write(
        dir.join("proyecto.toml"),
        "[roles.tecnica]\nacciones = [\"mergear\", \"autoriza:otra\"]\n",
    )
    .expect("fixture");
    let error = relay_config::leer(tmp.path()).expect_err("otra clave desconocida falla");
    assert!(error.to_string().contains("autoriza:otra"), "{error}");
}

#[test]
fn tope_invalido_avisa_y_cae_al_default() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&dir).expect("carpeta .agent-relay");
    std::fs::write(
        dir.join("proyecto.toml"),
        "[topes]\ndetenido_min = \"mucho\"\n",
    )
    .expect("fixture");
    let config = relay_config::leer(tmp.path()).expect("lo inválido no tumba");
    assert_eq!(config.topes.detenido_min, 30.0, "cae al default");
}

#[test]
fn roles_responden_como_python() {
    let config = leer_fixture();
    let roles = config.roles_vigentes();
    assert_eq!(relay_config::harness(&roles, "pm"), Some("grok"));
    assert_eq!(relay_config::modelo(&roles, "dev"), Some("gpt-6-luna"));
    assert!(relay_config::puede(&roles, "PO", "mergear"));
    assert!(!relay_config::puede(&roles, "claude", "aprobar:po"));
    assert!(!relay_config::puede(&roles, "nadie", "autoriza:tope"));
    assert!(!relay_config::puede(
        &roles,
        "claude",
        "autoriza:inexistente"
    ));
}

#[test]
fn the_mailbox_that_merges_is_the_role_holding_mergear() {
    // Merging is the tecnica role's action; without a declared tecnica
    // mailbox it reads the PO's (dueño 2026-12-18: tecnica falls back to the
    // PO mailbox, never to a hard-coded `claude`).
    let roles = leer_fixture().roles_vigentes();
    assert_eq!(
        relay_config::roles::buzon_con_accion(&roles, "mergear"),
        Some("PO")
    );
    assert_eq!(
        relay_config::roles::buzon_con_accion(&roles, "no-existe"),
        None
    );
}

#[test]
fn registro_solo_lectura() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let camino = tmp.path().join("proyectos.toml");
    std::fs::write(
        &camino,
        "[[proyecto]]\nrepo = \"/b\"\ngestion = \"/g\"\n\
         [[proyecto]]\nrepo = \"/a\"\ngestion = \"/g\"\n\
         [[pausado]]\ngestion = \"/vieja\"\n",
    )
    .expect("fixture");
    let registro = relay_config::leer_registro(&camino).expect("el registro se lee");
    let lista = registro.lista();
    assert_eq!(lista.len(), 2);
    assert_eq!(lista[0].repo, "/a", "lista ordena por repo");
    assert!(registro.pausada("/vieja"));
    assert!(!registro.pausada("/g"));
    let vacio =
        relay_config::leer_registro(&tmp.path().join("no-existe.toml")).expect("sin archivo");
    assert_eq!(vacio, relay_config::Registro::default());
}
