#![forbid(unsafe_code)]

//! Candado del muestreo retirado (TOKENS-MUESTREO-NATIVO): el muestreador de
//! tokens de PM y su entrada en el layout no vuelven, ni en Python ni en Rust.

#[test]
fn python_del_muestreo_fuera_sin_puente() {
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    assert!(
        !raiz.join("scripts/wakeup/token_samples.py").exists(),
        "el muestreador Python sigue vivo"
    );
    // RUST-94-CORTE-FINAL deletes scripts/core/layout.py, so there is no
    // table left to read: the missing file already pins that no sampling
    // entry or module is still declared.
    assert!(
        !raiz.join("scripts/core/layout.py").exists(),
        "el layout Python sigue vivo"
    );
}
