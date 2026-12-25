#![forbid(unsafe_code)]

//! PRESUPUESTO-TOKENS part A: a double store (map of session -> trio) proves
//! that tokens are summed per intento and attributed to the right one.

use relay_observe::metricas::despliegue::{LectorTokens, SesionRegistro};
use relay_observe::metricas::fecha::Ts;
use relay_observe::metricas::fuentes::TypedEvent;
use relay_observe::metricas::presupuesto::{calcular, percentil, Estado, Tokens};
use relay_observe::metricas::Ventana;
use relay_observe::observar::tokens::{Puerto, Totales};
use std::collections::{BTreeMap, HashMap};

struct Tienda {
    totales: HashMap<String, Totales>,
    ventana: HashMap<String, (i64, i64, i64)>,
}

impl Puerto for Tienda {
    fn totales(&self, sid: &str) -> Option<Totales> {
        self.totales.get(sid).copied()
    }
    fn totales_ventana(&self, sid: &str, _d: f64, _h: f64) -> Option<(i64, i64, i64)> {
        self.ventana.get(sid).copied()
    }
}

fn t(entrada: i64, cache: i64, salida: i64) -> Totales {
    Totales {
        entrada,
        cache,
        salida,
    }
}

fn ev(pedido: &str, kind: &str, ts: &str, sesion: Option<&str>) -> TypedEvent {
    TypedEvent {
        request: pedido.into(),
        kind: kind.into(),
        ts: Ts::parse(ts),
        reason: None,
        sesion: sesion.map(String::from),
        pr: None,
    }
}

#[test]
fn suma_sesiones_por_intento_y_clasifica() {
    let ahora = Ts::parse("2026-12-16T12:00:00-03:00").unwrap();
    let v = Ventana::nueva(7, ahora);
    let tienda = Tienda {
        totales: HashMap::from([
            ("s1".into(), t(100, 1000, 10)),
            ("s2".into(), t(50, 500, 5)),
            ("s3".into(), t(7, 70, 3)),
        ]),
        ventana: HashMap::from([("pm1".into(), (20, 200, 2))]),
    };
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &tienda,
    };
    let eventos = vec![
        ev("A", "Arrancado", "2026-12-15T10:00:00-03:00", Some("s1")),
        ev("A", "Arrancado", "2026-12-15T11:00:00-03:00", Some("s2")),
        ev("A", "Entregado", "2026-12-15T12:00:00-03:00", None),
        ev("B", "Arrancado", "2026-12-15T10:00:00-03:00", Some("s3")),
        ev("B", "Descartado", "2026-12-15T10:30:00-03:00", None),
        ev(
            "C",
            "Arrancado",
            "2026-12-15T10:00:00-03:00",
            Some("sfalta"),
        ),
        ev("C", "Entregado", "2026-12-15T10:30:00-03:00", None),
    ];
    let registro = vec![SesionRegistro {
        sesion: "pm1".into(),
        rol: "pm".into(),
        buzon: Some("PM-x".into()),
        harness: "opencode".into(),
    }];
    let inf = calcular(&eventos, &BTreeMap::new(), &registro, &lector, &v);
    let a = inf.intentos.iter().find(|i| i.pedido == "A").unwrap();
    assert_eq!(a.estado, Estado::Entregado);
    assert_eq!(
        a.tokens,
        Some(Tokens {
            entrada: 150,
            cache: 1500,
            salida: 15
        })
    );
    let b = inf.intentos.iter().find(|i| i.pedido == "B").unwrap();
    assert_eq!(b.estado, Estado::Caido);
    assert_eq!(
        b.tokens,
        Some(Tokens {
            entrada: 7,
            cache: 70,
            salida: 3
        })
    );
    let c = inf.intentos.iter().find(|i| i.pedido == "C").unwrap();
    assert_eq!(c.tokens, None, "missing session is sin dato, never zero");
    assert!(!inf.pm_dias.is_empty());
    assert!(inf
        .pm_dias
        .iter()
        .all(|d| d.buzon == "PM-x" && d.tokens.entrada == 20));
    assert!(inf.render(&v).contains("sin dato"));
}

#[test]
fn approved_from_another_harness_does_not_void_dev_tokens() {
    let ahora = Ts::parse("2026-12-16T12:00:00-03:00").unwrap();
    let v = Ventana::nueva(7, ahora);
    let tienda = Tienda {
        totales: HashMap::from([
            ("s-dev".into(), t(100, 1000, 10)),
            ("s-sup".into(), t(999, 999, 999)),
        ]),
        ventana: HashMap::new(),
    };
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &tienda,
    };
    let harnesses: BTreeMap<String, String> =
        BTreeMap::from([("s-sup".to_string(), "claude".to_string())]);
    let eventos = vec![
        ev("A", "Arrancado", "2026-12-15T10:00:00-03:00", Some("s-dev")),
        ev("A", "Approved", "2026-12-15T11:00:00-03:00", Some("s-sup")),
        ev("A", "Cerrado", "2026-12-15T12:00:00-03:00", Some("s-falta")),
    ];
    let inf = calcular(&eventos, &harnesses, &[], &lector, &v);
    let a = inf.intentos.iter().find(|i| i.pedido == "A").unwrap();
    assert_eq!(a.sesiones, vec!["s-dev".to_string()]);
    assert_eq!(
        a.tokens,
        Some(Tokens {
            entrada: 100,
            cache: 1000,
            salida: 10
        })
    );
}

#[test]
fn own_request_is_not_a_dev_attempt() {
    let ahora = Ts::parse("2026-12-16T12:00:00-03:00").unwrap();
    let v = Ventana::nueva(7, ahora);
    let tienda = Tienda {
        totales: HashMap::from([("s1".into(), t(10, 100, 1)), ("s2".into(), t(20, 200, 2))]),
        ventana: HashMap::new(),
    };
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &tienda,
    };
    let eventos = vec![
        ev(
            "PO-9",
            "Arrancado",
            "2026-12-15T10:00:00-03:00",
            Some("propio-PO-9"),
        ),
        ev("PO-9", "Entregado", "2026-12-15T11:00:00-03:00", None),
        ev("A", "Arrancado", "2026-12-15T10:00:00-03:00", Some("s1")),
        ev("A", "Entregado", "2026-12-15T11:00:00-03:00", None),
        // A ficticia alongside a real dev session does not void the real one.
        ev(
            "B",
            "Arrancado",
            "2026-12-15T10:00:00-03:00",
            Some("propio-B"),
        ),
        ev("B", "Arrancado", "2026-12-15T10:05:00-03:00", Some("s2")),
        ev("B", "Entregado", "2026-12-15T11:00:00-03:00", None),
    ];
    let inf = calcular(&eventos, &BTreeMap::new(), &[], &lector, &v);
    assert!(
        !inf.intentos.iter().any(|i| i.pedido == "PO-9"),
        "own request is not a dev attempt: {:?}",
        inf.intentos
    );
    let b = inf.intentos.iter().find(|i| i.pedido == "B").unwrap();
    assert_eq!(b.sesiones, vec!["s2".to_string()]);
    assert_eq!(b.tokens.map(|x| x.es()), Some(22));
}

#[test]
fn percentil_por_rango() {
    assert_eq!(percentil(&[], 0.5), None);
    assert_eq!(percentil(&[1, 2, 3, 4], 0.5), Some(2));
    assert_eq!(percentil(&[1, 2, 3, 4], 0.95), Some(4));
}
