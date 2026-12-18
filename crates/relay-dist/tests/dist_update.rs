//! `dist update` parity with `scripts/dist/update.py` (RUST-92-DIST, part A).
//!
//! Replaces `scripts/tests/integration/dist/test_update.py`: the digest
//! gate, the atomic swap with backup, offline rollback and both download
//! paths (fake forge, no network) now live here.

#![allow(clippy::expect_used)]

use relay_dist::update;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use relay_dist::forge::FakeForge;

fn sha_de(contenido: &[u8]) -> String {
    relay_dist::stored_zip::sha256_hex(contenido)
}

fn lado(base: &Path, nombre: &str, contenido: &[u8]) -> (PathBuf, PathBuf) {
    let pyz = base.join(format!("{nombre}.pyz"));
    let sha = base.join(format!("{nombre}-abc1234-macos.sha256"));
    std::fs::write(&pyz, contenido).expect("pyz");
    std::fs::write(&sha, format!("{}  relay.pyz\n", sha_de(contenido))).expect("sha");
    (pyz, sha)
}

#[test]
fn sha_esperado_lee_el_hex() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let digest = sha_de(b"nuevo");
    let sha = tmp.path().join("relay-x-macos.sha256");
    std::fs::write(&sha, format!("{digest}  relay.pyz\n")).expect("sha");
    assert_eq!(update::esperado_sha(&sha).expect("hex"), digest);
    std::fs::write(&sha, "vacio\n").expect("sha");
    assert!(update::esperado_sha(&sha).is_err());
    std::fs::write(&sha, "zzzz  relay.pyz\n").expect("sha");
    assert!(update::esperado_sha(&sha).is_err());
}

#[test]
fn verifica_solo_pasa_con_el_digest() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (pyz, sha) = lado(tmp.path(), "relay", b"nuevo");
    let binario = std::fs::read(&pyz).expect("lee");
    assert!(update::verifica(&binario, &sha).is_ok());
    assert!(update::verifica(b"otro", &sha).is_err());
}

#[test]
fn anterior_lleva_el_sufijo() {
    assert_eq!(
        update::anterior_de(Path::new("/bin/relay.pyz")),
        PathBuf::from("/bin/relay.pyz.anterior")
    );
}

#[test]
fn instala_guarda_la_anterior() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("bin").join("relay.pyz");
    let (nuevo, _) = lado(tmp.path(), "nuevo", b"relay-nuevo");
    assert!(
        !update::instala(&nuevo, &destino).expect("primera"),
        "sin previo"
    );
    assert_eq!(std::fs::read(&destino).expect("lee"), b"relay-nuevo");
    assert!(
        !update::anterior_de(&destino).exists(),
        "sin respaldo la primera vez"
    );
    let (nuevo2, _) = lado(tmp.path(), "nuevo2", b"relay-mas-nuevo");
    assert!(
        update::instala(&nuevo2, &destino).expect("segunda"),
        "con previo"
    );
    assert_eq!(std::fs::read(&destino).expect("lee"), b"relay-mas-nuevo");
    assert_eq!(
        std::fs::read(update::anterior_de(&destino)).expect("lee"),
        b"relay-nuevo"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(
            std::fs::metadata(&destino)
                .expect("meta")
                .permissions()
                .mode()
                & 0o111,
            0,
            "el destino queda ejecutable"
        );
    }
}

#[test]
fn rollback_vuelve_sin_red() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("relay.pyz");
    std::fs::write(&destino, b"relay-viejo").expect("viejo");
    let (nuevo, _) = lado(tmp.path(), "nuevo", b"relay-nuevo");
    update::instala(&nuevo, &destino).expect("instala");
    update::restaura(&destino).expect("rollback");
    assert_eq!(std::fs::read(&destino).expect("lee"), b"relay-viejo");
    update::restaura(&destino).expect("segundo rollback");
    assert_eq!(std::fs::read(&destino).expect("lee"), b"relay-nuevo");
}

#[test]
fn rollback_sin_anterior_rechaza() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("relay.pyz");
    std::fs::write(&destino, b"solo").expect("solo");
    let err = update::restaura(&destino).expect_err("sin anterior");
    assert!(err.to_string().contains("anterior"), "{err}");
    assert_eq!(std::fs::read(&destino).expect("lee"), b"solo");
}

// No Windows asset is published (activo_para returns None there).
#[cfg(unix)]
#[test]
fn feliz_por_gh_instala_y_guarda_anterior() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("bin").join("relay.pyz");
    std::fs::create_dir_all(destino.parent().expect("padre")).expect("padre");
    std::fs::write(&destino, b"relay-viejo").expect("viejo");
    let nuevo = b"relay-nuevo";
    let objetivo = update::activo_objetivo().expect("asset");
    let mut forge = FakeForge::default()
        .con("ultimo prueba/releases", Ok("abc1234"))
        .con("descargar prueba/releases abc1234", Ok(""))
        .con_descarga(nuevo, &format!("{}  {objetivo}\n", sha_de(nuevo)));
    forge.con_gh = true;
    let tag = update::actualizar(&forge, &destino, "gh", "prueba/releases", None, update::API)
        .expect("actualiza");
    assert_eq!(tag, "abc1234");
    assert_eq!(std::fs::read(&destino).expect("lee"), nuevo);
    assert_eq!(
        std::fs::read(update::anterior_de(&destino)).expect("lee"),
        b"relay-viejo"
    );
    assert_eq!(forge.descargados.borrow().len(), 1);
}

// No Windows asset is published (activo_para returns None there).
#[cfg(unix)]
#[test]
fn sha_distinto_no_instala() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("relay.pyz");
    std::fs::write(&destino, b"relay-viejo").expect("viejo");
    let mut forge = FakeForge::default()
        .con("ultimo prueba/releases", Ok("abc1234"))
        .con("descargar prueba/releases abc1234", Ok(""))
        .con_descarga(
            b"otro-contenido",
            &format!(
                "{}  {}\n",
                sha_de(b"nuevo"),
                update::activo_objetivo().expect("asset")
            ),
        );
    forge.con_gh = true;
    let err = update::actualizar(&forge, &destino, "gh", "prueba/releases", None, update::API)
        .expect_err("sha distinto");
    assert!(err.contains("sha256"), "{err}");
    assert_eq!(std::fs::read(&destino).expect("lee"), b"relay-viejo");
    assert!(!update::anterior_de(&destino).exists());
}

// No Windows asset is published (activo_para returns None there).
#[cfg(unix)]
#[test]
fn sin_gh_ni_token_error_claro() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("relay.pyz");
    std::fs::write(&destino, b"relay-viejo").expect("viejo");
    let forge = FakeForge::default();
    let err = update::actualizar(
        &forge,
        &destino,
        "/no-existe-gh",
        "prueba/releases",
        None,
        update::API,
    )
    .expect_err("sin gh ni token");
    assert!(err.contains(update::TOKEN_ENV), "{err}");
    assert_eq!(std::fs::read(&destino).expect("lee"), b"relay-viejo");
}

// No Windows asset is published (activo_para returns None there).
#[cfg(unix)]
#[test]
fn respaldo_con_token_sin_gh() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("relay.pyz");
    std::fs::write(&destino, b"relay-viejo").expect("viejo");
    let contenido = b"relay-por-token";
    let objetivo = update::activo_objetivo().expect("asset");
    let sha_nombre = format!("{objetivo}.sha256");
    let cuerpo = serde_json::json!({
        "tag_name": "def5678",
        "assets": [
            {"name": objetivo, "url": "https://api.github.com/x/binario"},
            {"name": sha_nombre, "url": "https://api.github.com/x/sha"},
        ],
    });
    let forge = FakeForge::default()
        .con_http(
            "https://api.github.com/repos/prueba/releases/releases/latest",
            "application/vnd.github+json",
            &serde_json::to_vec(&cuerpo).expect("json"),
        )
        .con_http(
            "https://api.github.com/x/binario",
            "application/octet-stream",
            contenido,
        )
        .con_http(
            "https://api.github.com/x/sha",
            "application/octet-stream",
            format!("{}  {objetivo}\n", sha_de(contenido)).as_bytes(),
        );
    let tag = update::actualizar(
        &forge,
        &destino,
        "/no-existe-gh",
        "prueba/releases",
        Some("tok-secreto-de-prueba"),
        "https://api.github.com",
    )
    .expect("actualiza por token");
    assert_eq!(tag, "def5678");
    assert_eq!(std::fs::read(&destino).expect("lee"), contenido);
    assert_eq!(
        std::fs::read(update::anterior_de(&destino)).expect("lee"),
        b"relay-viejo"
    );
}

// No Windows asset is published (activo_para returns None there).
#[cfg(unix)]
#[test]
fn ultimo_sin_assets_falla_claro() {
    let err = relay_dist::forge::ultimo_de(b"{}", "prueba/releases").expect_err("sin assets");
    assert!(
        err.to_string()
            .contains(update::activo_objetivo().expect("asset")),
        "{err}"
    );
    let err = relay_dist::forge::ultimo_de(b"no-json", "prueba/releases").expect_err("roto");
    assert!(err.to_string().contains("prueba/releases"), "{err}");
}

#[test]
fn acceso_denegado_huele_a_login() {
    for marca in [
        "auth",
        "login",
        "401",
        "404",
        "not found",
        "denied",
        "could not resolve",
    ] {
        assert!(update::es_falta_acceso(&format!("x {marca} y")), "{marca}");
    }
    assert!(!update::es_falta_acceso("todo bien"));
}

// No Windows asset is published (activo_para returns None there).
#[cfg(unix)]
#[test]
fn sin_acceso_error_claro_sin_cambios() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("relay.pyz");
    std::fs::write(&destino, b"relay-viejo").expect("viejo");
    let mut forge = FakeForge::default()
        .con("ultimo prueba/releases", Ok("abc1234"))
        .con(
            "descargar prueba/releases abc1234",
            Err("HTTP 404: Not Found - repositorio o release inexistente, o sin acceso"),
        );
    forge.con_gh = true;
    let err = update::actualizar(&forge, &destino, "gh", "prueba/releases", None, update::API)
        .expect_err("sin acceso");
    assert!(err.contains("acceso"), "{err}");
    assert!(err.contains("gh auth login"), "{err}");
    assert!(err.contains("sin cambios"), "{err}");
    assert_eq!(std::fs::read(&destino).expect("lee"), b"relay-viejo");
    assert!(!update::anterior_de(&destino).exists());
}

#[test]
fn auth_no_viaja_al_cambiar_de_host() {
    assert!(relay_dist::forge_cli::conserva_auth(
        "api.github.com",
        "https://api.github.com/otra-ruta"
    ));
    assert!(!relay_dist::forge_cli::conserva_auth(
        "api.github.com",
        "https://objects.githubusercontent.com/firmado?x=1"
    ));
}

#[test]
fn puente_rollback_responde_json() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("relay.pyz");
    std::fs::write(&destino, b"relay-viejo").expect("viejo");
    let (nuevo, _) = lado(tmp.path(), "nuevo", b"relay-nuevo");
    update::instala(&nuevo, &destino).expect("instala");
    let carga = serde_json::json!({
        "op": "dist.update",
        "destino": destino.to_string_lossy(),
        "rollback": true,
    });
    let respuesta = update::atender(&carga, "").expect("atiende");
    assert_eq!(
        respuesta.get("rollback").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(std::fs::read(&destino).expect("lee"), b"relay-viejo");
}

#[test]
fn tabla_macos_siempre_universal() {
    assert_eq!(
        update::activo_para("macos", "aarch64"),
        Some("relay-macos-universal")
    );
    assert_eq!(
        update::activo_para("macos", "x86_64"),
        Some("relay-macos-universal")
    );
}

#[test]
fn tabla_linux_solo_x86_64() {
    assert_eq!(
        update::activo_para("linux", "x86_64"),
        Some("relay-linux-x86_64")
    );
    assert_eq!(update::activo_para("linux", "aarch64"), None);
}

#[test]
fn tabla_windows_sin_binario() {
    assert_eq!(update::activo_para("windows", "x86_64"), None);
    assert_eq!(update::activo_para("windows", "aarch64"), None);
}

#[test]
fn tabla_resto_sin_binario() {
    assert_eq!(update::activo_para("freebsd", "x86_64"), None);
    assert_eq!(update::activo_para("linux", "arm"), None);
}
