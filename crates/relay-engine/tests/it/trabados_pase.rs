//! EVENTOS-TRABADOS: a `trabados.off` file beside `eventos.db` turns the
//! stuck-ticket pass off for that project.
#![allow(clippy::expect_used)]

use relay_avisos::drenar::Ejecutor;
use relay_engine_lanzador::trabados_pase::pasar_si_toca;

struct Nadie;

impl Ejecutor for Nadie {
    fn buzon_de_rol(&self, _: &str) -> Option<String> {
        None
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
}

#[test]
fn an_off_file_skips_the_pass_and_leaves_no_mark() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path().join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    let ruta = relay_log::ruta_db(&inbox);
    let base = relay_log::conectar(&ruta).expect("db");
    std::fs::write(ruta.with_file_name("trabados.off"), "").expect("off");

    let lineas = pasar_si_toca(
        &base,
        &inbox,
        None,
        1_800_000_000,
        "2026-12-08 20:00 +0000",
        &Nadie,
    );

    assert!(lineas.is_empty(), "{lineas:?}");
    assert!(!ruta.with_file_name("trabados.ts").exists(), "the pass ran");
}
