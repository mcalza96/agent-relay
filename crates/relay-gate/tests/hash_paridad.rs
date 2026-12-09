//! Paridad con `scripts/core/hash_tree.py` (RUST-93A, borrado).
//!
//! El hex lo capturó el Python sobre esta misma fixture antes de borrarlo;
//! el canónico en Rust es `relay_gate::arbol_generado::hash_archivos`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::arbol_generado::hash_archivos;

#[test]
fn hash_archivos_igual_que_python() {
    let arbol = tempfile::tempdir().unwrap();
    let base = arbol.path().join(".agent-relay");
    std::fs::create_dir_all(&base).unwrap();
    for (nombre, texto) in [("README.md", "hola README\n"), ("ORG.md", "hola ORG\n")] {
        std::fs::write(base.join(nombre), texto).unwrap();
    }
    assert_eq!(hash_archivos(arbol.path()), None);
    std::fs::write(base.join("FLUJO.md"), "hola FLUJO\n").unwrap();
    assert_eq!(
        hash_archivos(arbol.path()).as_deref(),
        Some("c09bf929f9405a9accd042a561155ed7e8ee05506bb45f6bb4f208fd34067da6")
    );
}
