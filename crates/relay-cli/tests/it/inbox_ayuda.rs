//! `relay inbox` with no action or `--help` prints the native usage, which
//! names `lanzar` (the Python help it fell to did not).

#[test]
fn inbox_help_is_native_and_names_lanzar() {
    for args in [&["inbox"][..], &["inbox", "--help"][..]] {
        let out = relay_core::testkit::bin::relay!()
            .args(args)
            .output()
            .unwrap();
        let texto = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert!(texto.contains("usage: relay inbox"), "{args:?}: {texto}");
        assert!(
            texto.contains("lanzar <inbox> --ticket"),
            "{args:?}: {texto}"
        );
    }
}
