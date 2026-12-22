//! AVISO-SIN-GATE-ENTREGA: `gate` declarado sin `gate_entrega` avisa qué
//! falta, la consecuencia y dónde hay ejemplos, en una o dos líneas;
//! con ambos o sin `gate` no sale nada.
#![allow(clippy::expect_used)]

use relay_config::proyecto::{aviso_sin_gate_entrega, desde_texto, ProyectoConfig};
use std::path::Path;

fn cfg(texto: &str) -> ProyectoConfig {
    desde_texto(texto, Path::new("/app/.agent-relay/proyecto.toml")).expect("config")
}

#[test]
fn con_gate_sin_gate_entrega_avisa_en_dos_lineas() {
    let aviso = aviso_sin_gate_entrega(&cfg("gate = \"true\"\n")).expect("avisa");
    assert!(aviso.contains("falta gate_entrega"), "{aviso}");
    assert!(aviso.contains("la entrega no prueba nada"), "{aviso}");
    assert!(aviso.contains("suite completa"), "{aviso}");
    assert!(aviso.contains("templates/gate/"), "{aviso}");
    assert!(aviso.lines().count() <= 2, "{aviso}");
}

#[test]
fn con_ambos_o_sin_gate_no_hay_aviso() {
    assert_eq!(
        aviso_sin_gate_entrega(&cfg("gate = \"true\"\ngate_entrega = \"true\"\n")),
        None
    );
    assert_eq!(
        aviso_sin_gate_entrega(&cfg("gate_entrega = \"true\"\n")),
        None
    );
    assert_eq!(aviso_sin_gate_entrega(&ProyectoConfig::vacia()), None);
}
