//! `layout_py::modulos` reads the annotated `MODULES` table (replaces the
//! Python `prefirma._ruta_modulo` over `core.layout.MODULES`).

use relay_rules::layout_py::modulos;

#[test]
fn lee_la_tabla_anotada_y_salta_filas_raras() {
    let fuente = "LAYERS: dict[str, int] = {\"core\": 0}\n\
MODULES: dict[str, tuple[str, str]] = {\n\
    # core (0)\n\
    \"gestion\": (\"core\", \"config\"),\n\
    \"build_cache\": (\"core\", \"build_cache\"),  # comment\n\
    \"pkg\": (\"harness\", \"__init__\"),\n\
    \"raro\": X,\n\
}\n";
    let m = modulos(fuente);
    assert_eq!(m.len(), 3);
    assert_eq!(m["gestion"], "scripts/core/config.py");
    assert_eq!(m["pkg"], "scripts/harness/__init__.py");
}

#[test]
fn la_tabla_real_del_repo() {
    let fuente = include_str!("../../../scripts/core/layout.py");
    let m = modulos(fuente);
    // Unión de borrados (M-93589): 59 en la base, 53 en main, 48 tras HUBS.
    // El candado es anti-truncado, no censo: las filas que importan se
    // afirman por nombre abajo.
    assert!(m.len() > 40, "{}", m.len());
    assert!(
        !m.contains_key("roles"),
        "roles.py went native in RUST-93B2-HUBS"
    );
    assert!(
        !m.contains_key("inbox"),
        "mailbox.py went native in RUST-93B2-HUBS"
    );
    let esperadas = fuente
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            t.starts_with('"') && t.contains(": (\"")
        })
        .count();
    assert!(esperadas > 0);
    assert_eq!(m.len(), esperadas);
    assert!(!m.contains_key("reviewer"));
}

#[test]
fn fuente_rota_o_sin_tabla_es_vacia() {
    assert!(modulos("MODULES: dict = {\"a\": (\"b\", \"c\")\n").is_empty());
    assert!(modulos("OTRO = {\"a\": (\"b\", \"c\")}\n").is_empty());
}
