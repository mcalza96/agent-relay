//! ESTADO-POR-HOOKS (c): the engine asks dev life and session stores
//! through the harness port (`relay_harness::fabrica`), never by harness
//! name. This lock counts the lines of `src/` that still name opencode, per
//! file: the list only goes down. A new file naming it, or a count that
//! grows, fails; a count that drops fails too until its entry is lowered,
//! so the list stays the truth.
#![allow(clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::Path;

/// Lines naming opencode (case-insensitive) per file under the engine
/// family's `src/`, 2026-12-19 (89 before this ticket). The engine was
/// split per domain (PARTIR-RELAY-ENGINE), so the key carries the crate.
const PERMITIDOS: &[(&str, usize)] = &[
    ("relay-engine/destinatario_envio.rs", 1),
    ("relay-engine/efectos_motor.rs", 3),
    ("relay-engine/lanzador/real.rs", 5),
    ("relay-engine/lanzador/registrar.rs", 1),
    ("relay-engine/proyeccion/cupo.rs", 5),
    ("relay-engine/recursos.rs", 2),
    ("relay-engine/revisores.rs", 5),
    ("relay-engine/sesion_dev.rs", 5),
    ("relay-engine-base/lanzador/entorno_dev.rs", 25),
    ("relay-engine-lanzador/carga_pase.rs", 2),
    ("relay-engine-motor/lanzador/tick_real.rs", 7),
    ("relay-engine-motor/motor_real.rs", 1),
];

const CRATES: &[&str] = &[
    "relay-engine",
    "relay-engine-base",
    "relay-engine-lanzador",
    "relay-engine-merge",
    "relay-engine-servicio",
    "relay-engine-entrega",
    "relay-engine-motor",
];

fn contar(dir: &Path, raiz: &Path, prefijo: &str, cuenta: &mut BTreeMap<String, usize>) {
    for entrada in std::fs::read_dir(dir).expect("src dir").flatten() {
        let ruta = entrada.path();
        if ruta.is_dir() {
            contar(&ruta, raiz, prefijo, cuenta);
        } else if ruta.extension().is_some_and(|e| e == "rs") {
            let texto = std::fs::read_to_string(&ruta).expect("source");
            let n = texto
                .lines()
                .filter(|l| l.to_lowercase().contains("opencode"))
                .count();
            if n > 0 {
                let rel = ruta.strip_prefix(raiz).expect("under src");
                cuenta.insert(
                    format!("{prefijo}/{}", rel.to_string_lossy().replace('\\', "/")),
                    n,
                );
            }
        }
    }
}

#[test]
fn el_motor_no_nombra_harness_nuevos_lista_que_solo_baja() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir");
    let mut hoy = BTreeMap::new();
    for c in CRATES {
        let raiz = crates.join(c).join("src");
        contar(&raiz, &raiz, c, &mut hoy);
    }
    let lista: BTreeMap<String, usize> = PERMITIDOS
        .iter()
        .map(|(f, n)| ((*f).to_string(), *n))
        .collect();
    let mut fallas = Vec::new();
    for (archivo, n) in &hoy {
        match lista.get(archivo) {
            None => fallas.push(format!(
                "{archivo} names opencode ({n} lines): ask through relay_harness::fabrica"
            )),
            Some(tope) if n > tope => fallas.push(format!(
                "{archivo}: {n} lines name opencode, the list allows {tope}"
            )),
            Some(tope) if n < tope => {
                fallas.push(format!(
                    "{archivo}: dropped to {n}, lower its entry from {tope}"
                ));
            }
            Some(_) => {}
        }
    }
    for archivo in lista.keys().filter(|f| !hoy.contains_key(*f)) {
        fallas.push(format!(
            "{archivo}: no longer names opencode, remove its entry"
        ));
    }
    assert!(fallas.is_empty(), "{}", fallas.join("\n"));
}
