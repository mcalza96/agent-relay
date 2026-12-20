//! Ticket snapshots over 10 real tickets (RUST-43 criterion 1).
//!
//! Fixtures are copies from the gestion (read-only inputs); the snapshots
//! lock `Ticket::parsear`. Both `clase:` spellings and `Depende de:` lists
//! are covered by the corpus. The old file-list section is dead text:
//! the parser ignores it.

use relay_rules::ticket::Ticket;

fn resumen(nombre: &str) -> String {
    let ruta = format!(
        "{}/tests/fixtures/tickets/{nombre}",
        env!("CARGO_MANIFEST_DIR")
    );
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|_| panic!("lee {ruta}"));
    let t = Ticket::parsear(&texto).unwrap_or_else(|_| panic!("parsea {ruta}"));
    format!(
        "id={} clase={} depende={}\nes_bug={}\n",
        t.id.as_deref().unwrap_or("-"),
        t.clase.as_deref().unwrap_or("-"),
        if t.depende_de.is_empty() {
            "-".to_string()
        } else {
            t.depende_de.join(", ")
        },
        t.clase
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("bug")),
    )
}

macro_rules! ficha {
    ($nombre:ident, $archivo:literal) => {
        #[test]
        fn $nombre() {
            insta::assert_snapshot!(resumen($archivo));
        }
    };
}

ficha!(t12_config, "RUST-12-CONFIG.md");
ficha!(t20_log, "RUST-20-LOG.md");
ficha!(t21b_un_escritor, "RUST-21B-UN-ESCRITOR-PY.md");
ficha!(t24_borra_python, "RUST-24-BORRA-PYTHON.md");
ficha!(t31_ruteo_identidad, "RUST-31-RUTEO-IDENTIDAD.md");
ficha!(t40_libro, "RUST-40-VEREDICTO-LIBRO.md");
ficha!(t41_runner, "RUST-41-RUNNER.md");
ficha!(t42_cola_merge, "RUST-42-COLA-MERGE.md");
ficha!(t43_reglas, "RUST-43-REGLAS.md");
ficha!(tidioma, "RUST-IDIOMA.md");
