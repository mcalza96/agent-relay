//! `registrar_proyecto`: appends `[[proyecto]]` to `proyectos.toml`
//! without touching what was already there, through `relay_core::fs`
//! path comparison (never text) and a temporary file plus rename.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

fn canonica(ruta: &Path) -> PathBuf {
    relay_core::fs::canonical(ruta).expect("canonical")
}

/// A temp world with real `repo` and `gestion` dirs; the registry path
/// points into a casa subdir that does not exist yet.
fn mundo() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = canonica(tmp.path());
    let repo = base.join("repo");
    let gestion = base.join("gestion");
    std::fs::create_dir_all(&repo).expect("repo");
    std::fs::create_dir_all(&gestion).expect("gestion");
    let camino = base.join("casa").join("proyectos.toml");
    (tmp, camino, repo, gestion)
}

#[test]
fn registrar_crea_la_carpeta_y_el_archivo_con_rutas_absolutas() {
    let (_tmp, camino, repo, gestion) = mundo();
    let agregada = relay_config::registrar_proyecto(&camino, &repo, &gestion)
        .expect("registra en archivo nuevo");
    assert!(agregada, "la entrada se agrego");
    let registro = relay_config::leer_registro(&camino).expect("el registro se lee");
    assert_eq!(registro.proyecto.len(), 1);
    assert_eq!(registro.proyecto[0].repo, repo.to_string_lossy());
    assert_eq!(registro.proyecto[0].gestion, gestion.to_string_lossy());
    assert!(repo.is_absolute() && gestion.is_absolute());
}

#[test]
fn registrar_conserva_comentarios_otros_proyectos_y_pausas() {
    let (_tmp, camino, repo, gestion) = mundo();
    std::fs::create_dir_all(camino.parent().expect("padre")).expect("casa");
    let otro_repo = camino
        .parent()
        .expect("padre")
        .parent()
        .expect("base")
        .join("otro-repo");
    std::fs::create_dir_all(&otro_repo).expect("otro repo");
    let original = format!(
        "# mi registro, a mano\n\
         [[proyecto]]\nrepo = {}\ngestion = {}\n\
         \n# pausa de prueba\n[[pausado]]\ngestion = \"/vieja\"\n",
        relay_core::testkit::repo::quoted_path(&otro_repo),
        relay_core::testkit::repo::quoted_path(&gestion)
    );
    std::fs::write(&camino, &original).expect("fixture");
    let agregada =
        relay_config::registrar_proyecto(&camino, &repo, &gestion).expect("registra conservando");
    assert!(agregada);
    let texto = std::fs::read_to_string(&camino).expect("relee");
    assert!(
        texto.starts_with(&original),
        "lo previo queda tal cual, byte a byte:\n{texto}"
    );
    assert!(texto.contains("[[proyecto]]"));
    let registro = relay_config::leer_registro(&camino).expect("se lee");
    assert_eq!(registro.proyecto.len(), 2);
    assert!(registro.pausada("/vieja"), "la pausa se conserva");
}

#[test]
fn registrar_dos_veces_no_duplica_ni_toca_el_archivo() {
    let (_tmp, camino, repo, gestion) = mundo();
    assert!(relay_config::registrar_proyecto(&camino, &repo, &gestion).expect("primera vez"));
    let antes = std::fs::read(&camino).expect("relee");
    let agregada =
        relay_config::registrar_proyecto(&camino, &repo, &gestion).expect("segunda vez no falla");
    assert!(!agregada, "ya estaba");
    assert_eq!(
        std::fs::read(&camino).expect("relee"),
        antes,
        "el archivo queda identico"
    );
    let registro = relay_config::leer_registro(&camino).expect("se lee");
    assert_eq!(registro.proyecto.len(), 1, "una sola entrada");
}

#[test]
fn registrar_mismo_repo_otra_gestion_falla_y_no_escribe() {
    let (_tmp, camino, repo, gestion) = mundo();
    let otra = camino.parent().expect("padre").join("../otra-gestion");
    std::fs::create_dir_all(&otra).expect("otra");
    let otra = canonica(&otra);
    assert!(relay_config::registrar_proyecto(&camino, &repo, &gestion).expect("primera vez"));
    let antes = std::fs::read(&camino).expect("relee");
    let error = relay_config::registrar_proyecto(&camino, &repo, &otra)
        .expect_err("mismo repo, otra gestion: debe fallar");
    let texto = error.to_string();
    assert!(texto.contains(&camino.display().to_string()), "{texto}");
    assert!(texto.contains(repo.to_string_lossy().as_ref()), "{texto}");
    assert!(
        texto.contains(gestion.to_string_lossy().as_ref()),
        "{texto}"
    );
    assert_eq!(
        std::fs::read(&camino).expect("relee"),
        antes,
        "nada cambio en disco"
    );
}

#[test]
fn registrar_archivo_ilegible_falla_nombrando_el_archivo_sin_tocar() {
    let (_tmp, camino, repo, gestion) = mundo();
    std::fs::create_dir_all(camino.parent().expect("padre")).expect("casa");
    let roto = b"esto no es [[toml\n".to_vec();
    std::fs::write(&camino, &roto).expect("fixture");
    let error = relay_config::registrar_proyecto(&camino, &repo, &gestion)
        .expect_err("un registro ilegible debe fallar");
    assert!(
        error.to_string().contains("proyectos.toml"),
        "nombra el archivo: {error}"
    );
    assert_eq!(std::fs::read(&camino).expect("relee"), roto, "sin tocar");
}

#[cfg(unix)]
#[test]
fn registrar_por_enlace_simbolico_no_duplica_la_entrada() {
    let (_tmp, camino, repo, gestion) = mundo();
    assert!(relay_config::registrar_proyecto(&camino, &repo, &gestion).expect("primera vez"));
    let antes = std::fs::read(&camino).expect("relee");
    let enlace_repo = camino.parent().expect("padre").join("repo-por-enlace");
    std::os::unix::fs::symlink(&repo, &enlace_repo).expect("symlink repo");
    let enlace_gestion = camino.parent().expect("padre").join("gestion-por-enlace");
    std::os::unix::fs::symlink(&gestion, &enlace_gestion).expect("symlink gestion");
    let agregada = relay_config::registrar_proyecto(&camino, &enlace_repo, &enlace_gestion)
        .expect("por enlaces no debe fallar");
    assert!(
        !agregada,
        "los enlaces resuelven al mismo par ya registrado"
    );
    assert_eq!(std::fs::read(&camino).expect("relee"), antes);
    let registro = relay_config::leer_registro(&camino).expect("se lee");
    assert_eq!(registro.proyecto.len(), 1);
}
