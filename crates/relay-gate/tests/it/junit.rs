//! JUnit root-attribute fallback: without `<testcase>` children the counts
//! come from the root `tests`/`failures`/`errors`/`skipped` attributes,
//! like the Python reader. Regression lock for the five restored
//! `unit.gate` tests that carry attribute-only fixtures (g414, PR364).

#![allow(clippy::expect_used)]

use std::collections::BTreeSet;

use relay_gate::junit::parse_bytes;

fn leer(xml: &str) -> relay_gate::junit::Summary {
    let (resumen, aviso, _, _) = parse_bytes(xml.as_bytes(), 0.0, &BTreeSet::new());
    assert!(aviso.is_none());
    resumen.expect("summary")
}

#[test]
fn attr_only_report_keeps_skipped() {
    let resumen = leer(
        r#"<?xml version="1.0"?><testsuite tests="2225" failures="0" errors="0" skipped="1"></testsuite>"#,
    );
    assert_eq!(resumen.tests, 2225);
    assert_eq!(resumen.fallidos, 0);
    assert_eq!(resumen.errores, 0);
    assert_eq!(resumen.saltados, 1);
}

#[test]
fn attr_only_report_keeps_failures_and_errors() {
    let resumen = leer(
        r#"<?xml version="1.0"?><testsuite tests="2164" failures="18" errors="9" skipped="1"></testsuite>"#,
    );
    assert_eq!(resumen.tests, 2164);
    assert_eq!(resumen.fallos, 27);
    assert_eq!(resumen.fallidos, 18);
    assert_eq!(resumen.errores, 9);
    assert_eq!(resumen.saltados, 1);
}

#[test]
fn cases_win_over_root_attributes() {
    let resumen = leer(
        r#"<?xml version="1.0"?><testsuite tests="2225" failures="18" errors="9" skipped="1"><testcase classname="suite" name="ok" time="0.1"/></testsuite>"#,
    );
    assert_eq!(resumen.tests, 2225);
    assert_eq!(resumen.fallidos, 0);
    assert_eq!(resumen.errores, 0);
    assert_eq!(resumen.saltados, 0);
}

/// One message per error, failures and known failures apart (the red run
/// judges each error's message; ROJO-JUNIT-CON-ERRORES test 6).
#[test]
fn every_error_brings_its_message_and_known_ones_are_set_apart() {
    let xml = "<testsuite tests=\"4\">\
        <testcase classname=\"pkg.test_x\" name=\"test_a\"><error message=\"list index out of range\"/></testcase>\
        <testcase classname=\"pkg.test_x\" name=\"test_b\"><error message=\"does not have the attribute 'nuevo'\"/></testcase>\
        <testcase classname=\"pkg.test_x\" name=\"test_c\"><failure message=\"1 != 2\"/></testcase>\
        <testcase classname=\"pkg.test_x\" name=\"test_conocido\"><error message=\"error conocido\"/></testcase>\
        </testsuite>";
    let known: BTreeSet<String> = ["pkg.test_x > test_conocido".to_string()].into();
    let (resumen, aviso, _, _) = parse_bytes(xml.as_bytes(), 0.0, &known);
    assert!(aviso.is_none());
    let resumen = resumen.expect("summary");
    assert_eq!((resumen.errores, resumen.fallidos), (2, 1));
    assert_eq!(
        resumen.errores_mensajes,
        vec![
            "list index out of range",
            "does not have the attribute 'nuevo'"
        ]
    );
    assert_eq!(resumen.conocidos, vec!["pkg.test_x > test_conocido"]);
}
