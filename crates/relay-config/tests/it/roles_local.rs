//! CONFIG-ROLES-LOCAL: `local.toml` fija `harness` y `modelo` de cada rol.
//!
//! Lo que depende de la máquina (harness instalado, modelo en uso) lo decide
//! `local.toml`; el resto de claves del rol conserva la precedencia de
//! siempre (el versionado gana) y cualquier otra clave de rol en `local.toml`
//! es error del lector estricto.
#![allow(clippy::expect_used, clippy::unwrap_used)]

fn proyecto(versionado: &str, local: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&dir).expect("carpeta .agent-relay");
    std::fs::write(dir.join("proyecto.toml"), versionado).expect("versionado");
    std::fs::write(dir.join("local.toml"), local).expect("local");
    tmp
}

#[test]
fn local_fija_harness_y_modelo_y_conserva_lo_versionado() {
    let tmp = proyecto(
        "[roles.dev]\nharness = \"grok\"\nmodelo = \"composer-2.5\"\nacciones = [\"asignar\"]\n",
        "[roles.dev]\nharness = \"claude\"\nmodelo = \"claude-sonnet-5-5\"\n",
    );
    let roles = relay_config::leer_estricto(tmp.path())
        .expect("la config se lee")
        .roles_vigentes();
    assert_eq!(
        relay_config::harness(&roles, "dev"),
        Some("claude"),
        "el harness de la máquina manda sobre el versionado"
    );
    assert_eq!(
        relay_config::modelo(&roles, "dev"),
        Some("claude-sonnet-5-5"),
        "el modelo de la máquina manda sobre el versionado"
    );
    assert_eq!(
        roles.get("dev").expect("rol dev").acciones,
        vec!["asignar".to_string()],
        "las acciones versionadas se conservan"
    );
}

#[test]
fn local_solo_puede_fijar_harness_y_modelo() {
    let tmp = proyecto(
        "[roles.dev]\nharness = \"grok\"\n",
        "[roles.dev]\nacciones = [\"asignar\"]\n",
    );
    let error = relay_config::leer_estricto(tmp.path()).expect_err("acciones en local es error");
    let texto = error.to_string();
    assert!(texto.contains("local.toml"), "nombra el archivo: {texto}");
    assert!(texto.contains("acciones"), "nombra la clave: {texto}");
}

#[test]
fn en_tolerante_el_local_no_cambia_la_politica() {
    let tmp = proyecto(
        "[roles.dev]\nharness = \"grok\"\n",
        "[roles.dev]\nacciones = [\"asignar\"]\n",
    );
    let roles = relay_config::leer(tmp.path())
        .expect("el tolerante no tumba")
        .roles_vigentes();
    assert!(
        roles.get("dev").expect("rol dev").acciones.is_empty(),
        "local.toml no fija acciones ni en modo tolerante"
    );
}

/// ORCA-ADAPTER: the dev role's surface is declared in the versioned file
/// and a machine may override it in `local.toml`, like `harness`; without
/// the key no surface is in force (today's direct launch).
#[test]
fn local_overrides_the_role_surface_and_absent_means_none() {
    let tmp = proyecto(
        "[roles.dev]\nharness = \"opencode\"\nsuperficie = \"ninguna\"\n",
        "[roles.dev]\nsuperficie = \"orca\"\n",
    );
    let cfg = relay_config::leer_estricto(tmp.path()).expect("the config reads");
    assert_eq!(cfg.superficie_dev().as_deref(), Some("orca"));
    let sin = proyecto("[roles.dev]\nharness = \"opencode\"\n", "");
    let cfg = relay_config::leer_estricto(sin.path()).expect("the config reads");
    assert_eq!(cfg.superficie_dev(), None, "absent key: direct launch");
}
