//! `decisiones_entrega::decisiones` (replaces the Python tests of
//! `register._decisiones_entrega`, AVISOS-VIEJOS).

#![allow(clippy::unwrap_used)]

use relay_engine_servicio::decisiones_entrega::decisiones;

const R: &str = "# Reporte\n\npreámbulo\n\n## R1 aaaaaaa1111\n\n### Decisiones fuera del ticket\n\nusé   jszip\ny otra\n\n### Bitácora\nx\n\n## R2 bbbbbbb2222\n\n### Decisiones fuera del ticket\nNinguna.\n\n## R3 ccccccc3333\nsin sección\n";

#[test]
fn sin_reporte_o_sin_seccion() {
    assert_eq!(decisiones(None, &[]), (None, true));
    assert_eq!(
        decisiones(Some("## R1\nnada\n"), &["aaaaaaa1111"]),
        (None, true)
    );
}

#[test]
fn sin_marca_vale_la_primera_ronda() {
    assert_eq!(
        decisiones(Some(R), &[]),
        (Some("usé jszip y otra".to_string()), true)
    );
    assert_eq!(
        decisiones(Some(R), &["zzzzzzz"]).0.as_deref(),
        Some("usé jszip y otra")
    );
}

#[test]
fn la_marca_elige_su_ronda() {
    assert_eq!(
        decisiones(Some(R), &["aaaaaaa1111ffff"]).0.as_deref(),
        Some("usé jszip y otra")
    );
    assert_eq!(
        decisiones(Some(R), &["bbbbbbb2222"]),
        (None, true),
        "ninguna no se cita"
    );
    assert_eq!(
        decisiones(Some(R), &["ccccccc3333"]),
        (None, false),
        "ronda sin sección"
    );
}

#[test]
fn marca_en_el_preambulo_cae_a_la_primera() {
    let t = "commit ddddddd9999 entregado\n\n## R1\n## Decisiones fuera del ticket\nuna\n";
    assert_eq!(
        decisiones(Some(t), &["ddddddd9999"]),
        (Some("una".to_string()), true)
    );
}

#[test]
fn recorta_a_600() {
    let t = format!("## Decisiones fuera del ticket\n{}\n", "x".repeat(700));
    assert_eq!(decisiones(Some(&t), &[]).0.unwrap().chars().count(), 600);
}
