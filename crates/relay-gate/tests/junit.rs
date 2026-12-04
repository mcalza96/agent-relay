//! JUnit root-attribute fallback: without `<testcase>` children the counts
//! come from the root `tests`/`failures`/`errors`/`skipped` attributes,
//! like the Python reader. Regression lock for the five restored
//! `unit.gate` tests that carry attribute-only fixtures (g414, PR364).

#![allow(clippy::expect_used)]

use std::collections::BTreeSet;

use relay_gate::junit::parse_bytes;

fn leer(xml: &str) -> relay_gate::junit::Summary {
    let (resumen, aviso, _) = parse_bytes(xml.as_bytes(), 0.0, &BTreeSet::new());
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
