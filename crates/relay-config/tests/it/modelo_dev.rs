//! One effective `[roles.dev].modelo`: the app checkout wins and a diverging
//! gestión declaration is named with both files and both values.
#![allow(clippy::expect_used)]

use relay_config::proyecto::{aviso_modelo_dev, desde_texto, ProyectoConfig};
use std::path::Path;

fn cfg(texto: &str, ruta: &str) -> ProyectoConfig {
    desde_texto(texto, Path::new(ruta)).expect("config")
}

fn app(modelo: &str) -> ProyectoConfig {
    cfg(
        &format!("[roles.dev]\nmodelo = \"{modelo}\"\n"),
        "/app/.agent-relay/proyecto.toml",
    )
}

fn gestion(modelo: &str) -> ProyectoConfig {
    cfg(
        &format!("[roles.dev]\nmodelo = \"{modelo}\"\n"),
        "/gestion/.agent-relay/proyecto.toml",
    )
}

#[test]
fn diverging_dev_models_name_both_files_and_values() {
    let aviso =
        aviso_modelo_dev(&app("opencode-go/app"), &gestion("opencode-go/viejo")).expect("avisa");
    assert!(aviso.contains("opencode-go/app"), "{aviso}");
    assert!(aviso.contains("opencode-go/viejo"), "{aviso}");
    assert!(aviso.contains("/app/.agent-relay/proyecto.toml"), "{aviso}");
    assert!(
        aviso.contains("/gestion/.agent-relay/proyecto.toml"),
        "{aviso}"
    );
}

#[test]
fn the_same_model_or_a_single_source_is_silent() {
    assert_eq!(
        aviso_modelo_dev(&app("opencode-go/m"), &gestion("opencode-go/m")),
        None
    );
    let vacia = ProyectoConfig::vacia();
    assert_eq!(aviso_modelo_dev(&app("opencode-go/m"), &vacia), None);
    assert_eq!(aviso_modelo_dev(&vacia, &gestion("opencode-go/m")), None);
}

#[test]
fn por_defecto_completes_the_comparison() {
    let app = cfg(
        "[roles.dev]\nmodelo = \"opencode-go/app\"\n",
        "/app/.agent-relay/proyecto.toml",
    );
    let gestion = cfg(
        "[por_defecto.dev]\nmodelo = \"opencode-go/viejo\"\n",
        "/gestion/.agent-relay/proyecto.toml",
    );
    let aviso = aviso_modelo_dev(&app, &gestion).expect("avisa");
    assert!(aviso.contains("opencode-go/app"), "{aviso}");
    assert!(aviso.contains("opencode-go/viejo"), "{aviso}");
}
