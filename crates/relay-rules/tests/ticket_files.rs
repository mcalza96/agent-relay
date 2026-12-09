//! Fail-fast de `status alta` sin `## Files` con rutas (FLUJO-FILES-SIN-BACKTICKS).
//!
//! Un test por criterio: sin sección exacta rechaza nombrando la línea;
//! `## Files` sin backticks rechaza y con ≥1 ruta acepta; el mensaje dice
//! cómo arreglarlo (renombrar la sección, poner backticks). La prosa con
//! backticks sigue ignorada: el parser no se afloja.
#![allow(clippy::expect_used)]

use relay_rules::ticket::Ticket;

#[test]
fn sin_seccion_files_exacta_rechaza_nombrando_la_linea() {
    let texto =
        "# GATE-TIPOS-TEST · y\n\nclase: bug\n\n## Alcance (Files)\n\n- `crates/a/src/b.rs`\n";
    let msg = Ticket::exigir_archivos(texto)
        .expect_err("sin `## Files` exacta rechaza")
        .to_string();
    assert!(msg.contains("línea 5"), "nombra la línea: {msg}");
    assert!(
        Ticket::parsear(texto).expect("parsea").archivos.is_empty(),
        "el parser ignora la sección mal titulada"
    );
}

#[test]
fn files_sin_backticks_rechaza_y_con_ruta_acepta() {
    let sin_rutas = "# T-2 · z\n\nclase: mejora\n\n## Files\n\n- prosa con `frag` dentro\n";
    assert!(
        Ticket::exigir_archivos(sin_rutas).is_err(),
        "prosa con backticks no cuenta como ruta"
    );
    let rutas = Ticket::exigir_archivos(
        "# T-2 · z\n\nclase: mejora\n\n## Files\n\n- `crates/a/src/b.rs`\n",
    )
    .expect("con ≥1 ruta acepta");
    assert_eq!(rutas, vec!["crates/a/src/b.rs"]);
}

#[test]
fn el_rechazo_dice_como_arreglarlo() {
    for texto in [
        "# T-3 · w\n\nclase: bug\n\n## Alcance (Files)\n\n- `a/b.rs`\n",
        "# T-4 · v\n\nclase: bug\n\n## Files\n\n- sin rutas aquí\n",
        "# T-5 · u\n\nclase: bug\n\nsin sección de archivos\n",
    ] {
        let msg = Ticket::exigir_archivos(texto)
            .expect_err("rechaza")
            .to_string();
        assert!(msg.contains("## Files"), "cómo titular la sección: {msg}");
        assert!(msg.contains("backticks"), "cómo declarar las rutas: {msg}");
    }
}
