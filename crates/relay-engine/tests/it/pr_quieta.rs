//! PR-QUIETA: no open PR waits hours without a next step and an owner.
//!
//! One engine rule (`PrQuieta`, next to `Stuck` in `reglas.rs`, pure
//! decision in `pr_quieta.rs`) derives the step and its owner from facts:
//! a red gate (the PM reworks/relaunches), a requested signature nobody
//! gave (the PO signs), a green gate plus the signature with no merge
//! queued (the PM follows the merge up), an empty diff against main with
//! the receipt `closed` (the motor closes the PR on the forge itself).
//! Past the quiet tope (`[topes].pr_quieta_min`, 30 min) with no new fact
//! the rule opens ONE `[encargo]` with `--objeto pr:<N>` to the owner
//! naming the step; a new fact drops the watch silently, never a timeout.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use relay_engine::avanzar::{pasar, Contexto, Efectos, Falla, Proyecto, Regla};
use relay_engine::pr_quieta::{self, Dueno, Paso};
use relay_engine::reglas::{Mundo, PrQuieta};
use serde_json::{json, Value};

const AHORA: f64 = 1_000_000.0;
const TOPE_S: f64 = 900.0;
const QUIETA_S: f64 = 30.0 * 60.0;

#[derive(Default)]
struct Efe {
    recibos: BTreeMap<String, Value>,
    avisos: Vec<(String, String, String)>,
    estados: Vec<String>,
}

impl Efectos for Efe {
    fn proyectar(
        &mut self,
        datos: &Value,
        campos: Value,
        quitar: &[&str],
    ) -> Result<Value, String> {
        let id = datos["id"].as_str().unwrap().to_string();
        let mut actual = self
            .recibos
            .get(&id)
            .cloned()
            .unwrap_or_else(|| datos.clone());
        let m = actual.as_object_mut().unwrap();
        for k in quitar {
            m.remove(*k);
        }
        for (k, v) in campos.as_object().unwrap() {
            m.insert(k.clone(), v.clone());
        }
        self.recibos.insert(id, actual.clone());
        Ok(actual)
    }
    fn avisar(&mut self, buzon: &str, ticket: &str, _hecho: Option<&str>, texto: &str) {
        self.avisos
            .push((buzon.into(), ticket.into(), texto.into()));
    }
    fn estado(&mut self, _ticket: &str, texto: &str) {
        self.estados.push(texto.into());
    }
}

#[derive(Default)]
struct Falso {
    abierta: Option<bool>,
    rojo: bool,
    verde: bool,
    firmado: bool,
    vacio: Option<bool>,
    cerradas: Vec<u64>,
    comentarios: Vec<String>,
    tope_min: Option<f64>,
}

impl Mundo for Falso {
    fn relay(&mut self, _args: &[&str]) -> Result<String, Falla> {
        Ok(String::new())
    }
    fn sesion_viva(&self, _datos: &Value) -> bool {
        false
    }
    fn tope_detenido_s(&self, _p: &str) -> f64 {
        1800.0
    }
    fn tope_gate_s(&self, _p: &str) -> f64 {
        TOPE_S
    }
    fn tope_quieta_s(&self, _p: &str) -> f64 {
        self.tope_min.map_or(QUIETA_S, |m| m * 60.0)
    }
    fn gate_rojo(&self, _p: &str, _pr: u64, _head: &str) -> bool {
        self.rojo
    }
    fn gate_verde(&self, _p: &str, _pr: u64, _head: &str) -> bool {
        self.verde
    }
    fn firmado_pr(&self, _pr: u64, _head: &str) -> bool {
        self.firmado
    }
    fn diff_vacio(&self, _p: &str, _h: &str) -> Option<bool> {
        self.vacio
    }
    fn linea(&self, _nombre: &str) -> Option<Value> {
        None
    }
    fn existe(&self, _d: &str) -> bool {
        true
    }
    fn estado_fila(&self, _e: &Value) -> Option<String> {
        None
    }
    fn conversacion(&self, _p: &str, _n: &str, _pr: u64) -> Result<(Value, Value), Falla> {
        Err(Falla::Error("sin datos".into()))
    }
    fn pr_abierta(&self, _p: &str, _pr: u64) -> Option<bool> {
        self.abierta
    }
    fn head_real(&self, _p: &str, _pr: u64) -> Result<String, Falla> {
        Err(Falla::Error("sin head".into()))
    }
    fn firmas(&self) -> Vec<Value> {
        Vec::new()
    }
    fn filas_gate(&self, _p: &str) -> Option<Vec<Value>> {
        None
    }
    fn arbol_de_main(&self, _p: &str, _h: &str) -> Option<String> {
        None
    }
    fn asegurar(&mut self, _n: &str, _r: &[(String, Value)]) -> Result<(u64, String), Falla> {
        Err(Falla::Error("sin PR".into()))
    }
    fn comentar(&mut self, _p: &str, _pr: u64, texto: &str) -> Result<(), Falla> {
        self.comentarios.push(texto.into());
        Ok(())
    }
    fn cerrar_pr(&mut self, _p: &str, pr: u64, comentario: &str) -> Result<(), String> {
        self.cerradas.push(pr);
        self.comentarios.push(comentario.into());
        Ok(())
    }
}

fn entrada(id: &str) -> Value {
    json!({"id": id, "ticket": "T-1", "pm": "PM-x", "project": "/repo",
           "branch": format!("dev/{id}"), "base": "abc"})
}

fn entregado(id: &str, extra: Value) -> Value {
    let mut d = json!({"id": id, "project": "/repo", "status": "delivered",
                       "commit": "c1", "pr": 5, "pr_head": "h2"});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    d
}

/// One pass with only the quiet-PR rule; returns the world and the effects.
fn correr(mundo: Falso, id: &str, recibo: Value, ahora: f64, efe: Efe) -> (Falso, Efe) {
    let mut efe = efe;
    efe.recibos
        .entry(id.into())
        .or_insert_with(|| recibo.clone());
    let actual = vec![(id.to_string(), efe.recibos[id].clone())];
    let entradas: BTreeMap<String, Value> = [(id.to_string(), entrada(id))].into();
    let celda = RefCell::new(mundo);
    {
        let mut ctx = Contexto {
            inbox: Path::new("/g/inbox"),
            ahora,
            po: "claude",
            efectos: &mut efe,
        };
        let mut regla = PrQuieta { mundo: &celda };
        let mut reglas: [&mut dyn Regla; 1] = [&mut regla];
        pasar(
            &mut ctx,
            &actual,
            &entradas,
            &|_| Proyecto {
                encendido: true,
                tope_s: TOPE_S,
            },
            &mut reglas,
        );
    }
    (celda.into_inner(), efe)
}

fn base() -> pr_quieta::Entrada {
    pr_quieta::Entrada {
        pr_abierta: true,
        gate_rojo: false,
        gate_verde: false,
        firma_pedida: false,
        firmada: false,
        merge_encolado: false,
        diff_vacio: false,
        recibo_cerrado: false,
    }
}

// ------------------------------------------------------- criterion 1: steps

#[test]
fn gate_rojo_deriva_rework_del_pm() {
    let e = pr_quieta::Entrada {
        gate_rojo: true,
        firma_pedida: true,
        ..base()
    };
    assert_eq!(pr_quieta::decidir(&e), Some((Paso::GateRojo, Dueno::Pm)));
    assert_eq!(Paso::GateRojo.dueno(), Dueno::Pm);
}

#[test]
fn firma_pedida_sin_firmar_deriva_firma_del_po() {
    let e = pr_quieta::Entrada {
        firma_pedida: true,
        ..base()
    };
    assert_eq!(pr_quieta::decidir(&e), Some((Paso::FirmaPedida, Dueno::Po)));
    assert_eq!(Paso::FirmaPedida.dueno(), Dueno::Po);
}

#[test]
fn verde_firmada_sin_encolar_deriva_mergear_del_pm() {
    let e = pr_quieta::Entrada {
        gate_verde: true,
        firma_pedida: true,
        firmada: true,
        ..base()
    };
    assert_eq!(
        pr_quieta::decidir(&e),
        Some((Paso::ListaParaMerge, Dueno::Pm))
    );
}

#[test]
fn diff_vacio_con_recibo_closed_deriva_cerrar_la_pr() {
    let e = pr_quieta::Entrada {
        diff_vacio: true,
        recibo_cerrado: true,
        ..base()
    };
    assert_eq!(pr_quieta::decidir(&e), Some((Paso::CierreVacio, Dueno::Pm)));
    // Priority: the empty diff closes even over a red gate.
    let e = pr_quieta::Entrada {
        gate_rojo: true,
        diff_vacio: true,
        recibo_cerrado: true,
        ..base()
    };
    assert_eq!(pr_quieta::decidir(&e), Some((Paso::CierreVacio, Dueno::Pm)));
    // Priority: red beats the requested signature, the signature beats
    // a ready merge.
    let roja_firmada = pr_quieta::Entrada {
        gate_rojo: true,
        firma_pedida: true,
        ..base()
    };
    assert_eq!(
        pr_quieta::decidir(&roja_firmada),
        Some((Paso::GateRojo, Dueno::Pm))
    );
}

#[test]
fn sin_pr_abierta_o_sin_paso_no_hay_decision() {
    let cerrada = pr_quieta::Entrada {
        pr_abierta: false,
        gate_rojo: true,
        ..base()
    };
    assert_eq!(pr_quieta::decidir(&cerrada), None);
    // Green but unsigned: the signature is still the step.
    let verde_sin_firma = pr_quieta::Entrada {
        gate_verde: true,
        firma_pedida: true,
        ..base()
    };
    assert_eq!(
        pr_quieta::decidir(&verde_sin_firma),
        Some((Paso::FirmaPedida, Dueno::Po))
    );
    // Green, signed, merge queued: the motor waits, nobody is nudged.
    let encolada = pr_quieta::Entrada {
        gate_verde: true,
        firma_pedida: true,
        firmada: true,
        merge_encolado: true,
        ..base()
    };
    assert_eq!(pr_quieta::decidir(&encolada), None);
    // Gate running (no red, no green): the verdict still owns the wait.
    assert_eq!(pr_quieta::decidir(&base()), None);
}

// --------------------------------- criterion 2: one obligation on quiet

/// First sight records the watch without notifying; past the tope with
/// the same head and step the rule opens ONE `[encargo]` with
/// `--objeto pr:<N>` to the owner naming the step; a third pass adds
/// nothing.
#[test]
fn quieta_sin_hecho_nuevo_abre_una_obligacion_al_dueno() {
    let mundo = || Falso {
        abierta: Some(true),
        rojo: true,
        ..Falso::default()
    };
    let recibo = entregado("r1", json!({}));
    let (m, e) = correr(mundo(), "r1", recibo, AHORA, Efe::default());
    assert!(m.cerradas.is_empty(), "a quiet PR is never closed");
    assert!(e.avisos.is_empty(), "first sight only records");
    assert_eq!(e.recibos["r1"]["pr_quieta"]["paso"], "gate-rojo");
    // Same head and step before the tope: still quiet, no notice.
    let (m, e) = correr(
        Falso {
            abierta: Some(true),
            rojo: true,
            ..Falso::default()
        },
        "r1",
        Value::Null,
        AHORA + QUIETA_S - 1.0,
        e,
    );
    assert!(e.avisos.is_empty());
    assert!(m.cerradas.is_empty());
    // Past the tope: ONE obligation to the PM with the object and the step.
    let (_, e) = correr(
        Falso {
            abierta: Some(true),
            rojo: true,
            ..Falso::default()
        },
        "r1",
        Value::Null,
        AHORA + QUIETA_S + 1.0,
        e,
    );
    assert_eq!(e.avisos.len(), 1, "exactly one obligation");
    assert_eq!(e.avisos[0].0, "PM-x");
    assert_eq!(e.avisos[0].1, "T-1");
    assert!(
        e.avisos[0].2.contains("--objeto pr:5"),
        "names the PR object: {}",
        e.avisos[0].2
    );
    assert!(
        e.avisos[0].2.contains("gate en rojo"),
        "names the step: {}",
        e.avisos[0].2
    );
    // A third pass on the same quiet PR adds nothing.
    let (_, e) = correr(
        Falso {
            abierta: Some(true),
            rojo: true,
            ..Falso::default()
        },
        "r1",
        Value::Null,
        AHORA + 2.0 * QUIETA_S,
        e,
    );
    assert_eq!(e.avisos.len(), 1, "no duplicate notices");
}

/// The signature step goes to the PO mailbox, not the PM one.
#[test]
fn firma_quieta_obliga_al_po() {
    let mundo = || Falso {
        abierta: Some(true),
        ..Falso::default()
    };
    let (_, e) = correr(
        mundo(),
        "r1",
        entregado("r1", json!({})),
        AHORA,
        Efe::default(),
    );
    assert!(e.avisos.is_empty());
    let (_, e) = correr(mundo(), "r1", Value::Null, AHORA + QUIETA_S + 1.0, e);
    assert_eq!(e.avisos.len(), 1);
    assert_eq!(e.avisos[0].0, "claude", "the PO owns the signature");
    assert!(e.avisos[0].2.contains("firma pedida sin firmar"));
    assert!(e.avisos[0].2.contains("--objeto pr:5"));
}

/// A new fact (head, gate row, signature) drops the watch silently: no
/// notice for the old step, the clock restarts for the new one and a
/// notice needs its own quiet window.
#[test]
fn hecho_nuevo_cierra_la_marca_sin_duplicar() {
    let rojo = || Falso {
        abierta: Some(true),
        rojo: true,
        ..Falso::default()
    };
    let (_, e) = correr(
        rojo(),
        "r1",
        entregado("r1", json!({})),
        AHORA,
        Efe::default(),
    );
    let (_, e) = correr(rojo(), "r1", Value::Null, AHORA + QUIETA_S + 1.0, e);
    assert_eq!(e.avisos.len(), 1);
    // The head moves (a push) while the gate stays red: the mark drops
    // silently and restarts, no second notice for the old head.
    let mut nuevo = e.recibos["r1"].clone();
    nuevo["pr_head"] = json!("h3");
    let mut efe = e;
    efe.recibos.insert("r1".into(), nuevo);
    let (_, e) = correr(rojo(), "r1", Value::Null, AHORA + QUIETA_S + 2.0, efe);
    assert_eq!(e.avisos.len(), 1, "the new fact closes it, no timeout");
    assert_eq!(e.recibos["r1"]["pr_quieta"]["head"], "h3");
    assert_eq!(e.recibos["r1"]["pr_quieta"]["avisado"], false);
    // The new head needs its own quiet window before any notice.
    let (_, e) = correr(rojo(), "r1", Value::Null, AHORA + 2.0 * QUIETA_S + 3.0, e);
    assert_eq!(e.avisos.len(), 2, "one notice per quiet head");
    assert!(e.avisos[1].2.contains("h3"));
    // The gate turns green and the PO signs: the step changes, the watch
    // restarts silently.
    let mut verde = e.recibos["r1"].clone();
    verde["pr_head"] = json!("h3");
    let mut efe = e;
    efe.recibos.insert("r1".into(), verde);
    let (_, e) = correr(
        Falso {
            abierta: Some(true),
            verde: true,
            firmado: true,
            ..Falso::default()
        },
        "r1",
        Value::Null,
        AHORA + 2.0 * QUIETA_S + 2.0,
        efe,
    );
    assert_eq!(
        e.avisos.len(),
        2,
        "a resolved step drops the mark without notice"
    );
    assert_eq!(e.recibos["r1"]["pr_quieta"]["paso"], "lista-para-merge");
}

/// The step text names every case and the PR object.
#[test]
fn texto_obligacion_nombra_paso_y_objeto() {
    for (paso, espera) in [
        (Paso::GateRojo, "gate en rojo"),
        (Paso::FirmaPedida, "firma pedida sin firmar"),
        (Paso::ListaParaMerge, "verde + firmada sin encolar"),
        (Paso::CierreVacio, "diff vacío"),
    ] {
        let texto = pr_quieta::texto_obligacion("T-1", "r1", 7, "h2", paso);
        assert!(texto.contains("--objeto pr:7"), "{paso:?}");
        assert!(texto.contains(espera), "{paso:?}");
    }
    assert_eq!(pr_quieta::tope_s(30.0), 1800.0);
    assert_eq!(pr_quieta::tope_s(0.0), 1800.0, "fail closed");
}

// -------------------------------- criterion 3: closed + empty closes the PR

/// Only a proven empty diff with a `closed` receipt and a still-open PR
/// closes it: anything else leaves the forge alone.
#[test]
fn solo_el_vacio_probado_cierra() {
    assert!(pr_quieta::debe_cerrar_vacia(true, true, Some(true)));
    for (cerrado, abierta, vacio) in [
        (false, true, Some(true)),
        (true, false, Some(true)),
        (true, true, Some(false)),
        (true, true, None),
    ] {
        assert!(
            !pr_quieta::debe_cerrar_vacia(cerrado, abierta, vacio),
            "{cerrado} {abierta} {vacio:?}"
        );
    }
}

fn cerrada(id: &str, status: &str) -> Value {
    entregado(
        id,
        json!({"status": status, "pr": 7, "pr_head": "h9",
               "ticket": "T-9", "pm": "PM-z"}),
    )
}

#[test]
fn recibo_closed_con_diff_vacio_cierra_la_pr_en_github() {
    let recibos = vec![("r9".to_string(), cerrada("r9", "closed"))];
    let mundo = RefCell::new(Falso {
        abierta: Some(true),
        vacio: Some(true),
        ..Falso::default()
    });
    let mut avisos = Vec::new();
    let salidas = PrQuieta::barrer(&recibos, &mundo, "claude", &mut avisos);
    assert_eq!(mundo.borrow().cerradas, vec![7]);
    let comentario = &mundo.borrow().comentarios[0];
    assert!(comentario.contains("h9"), "names the head: {comentario}");
    assert_eq!(salidas.len(), 1);
    assert_eq!(avisos.len(), 1);
    assert_eq!(avisos[0].0, "PM-z");
    assert_eq!(avisos[0].1, "T-9");
}

#[test]
fn barrer_no_toca_lo_que_no_es_vacio_probado() {
    // Delivered (open) receipts never reach the sweep; a non-empty diff,
    // an unknown diff and a forge-closed PR leave the forge alone.
    for (status, vacio, abierta) in [
        ("delivered", Some(true), Some(true)),
        ("closed", Some(false), Some(true)),
        ("closed", None, Some(true)),
        ("closed", Some(true), Some(false)),
        ("closed", Some(true), None),
    ] {
        let recibos = vec![("r9".to_string(), cerrada("r9", status))];
        let mundo = RefCell::new(Falso {
            abierta,
            vacio,
            ..Falso::default()
        });
        let mut avisos = Vec::new();
        let salidas = PrQuieta::barrer(&recibos, &mundo, "claude", &mut avisos);
        assert!(
            mundo.borrow().cerradas.is_empty(),
            "{status} {vacio:?} {abierta:?}"
        );
        assert!(salidas.is_empty());
        assert!(avisos.is_empty());
    }
    // A receipt without PR data is skipped without a forge read.
    let sin_pr = vec![("r9".to_string(), entregado("r9", json!({"pr": 0})))];
    let mundo = RefCell::new(Falso::default());
    let mut avisos = Vec::new();
    assert!(PrQuieta::barrer(&sin_pr, &mundo, "claude", &mut avisos).is_empty());
    assert!(avisos.is_empty());
}

#[test]
fn fallo_al_cerrar_avisa_y_reintenta_sin_cerrar_de_mas() {
    struct MundoFalla {
        base: Falso,
    }
    impl Mundo for MundoFalla {
        fn relay(&mut self, _a: &[&str]) -> Result<String, Falla> {
            Ok(String::new())
        }
        fn sesion_viva(&self, _d: &Value) -> bool {
            false
        }
        fn tope_detenido_s(&self, _p: &str) -> f64 {
            1800.0
        }
        fn tope_gate_s(&self, _p: &str) -> f64 {
            TOPE_S
        }
        fn linea(&self, _n: &str) -> Option<Value> {
            None
        }
        fn existe(&self, _d: &str) -> bool {
            true
        }
        fn estado_fila(&self, _e: &Value) -> Option<String> {
            None
        }
        fn conversacion(&self, _p: &str, _n: &str, _pr: u64) -> Result<(Value, Value), Falla> {
            Err(Falla::Error("sin datos".into()))
        }
        fn pr_abierta(&self, _p: &str, _pr: u64) -> Option<bool> {
            self.base.abierta
        }
        fn diff_vacio(&self, _p: &str, _h: &str) -> Option<bool> {
            self.base.vacio
        }
        fn head_real(&self, _p: &str, _pr: u64) -> Result<String, Falla> {
            Err(Falla::Error("sin head".into()))
        }
        fn firmas(&self) -> Vec<Value> {
            Vec::new()
        }
        fn filas_gate(&self, _p: &str) -> Option<Vec<Value>> {
            None
        }
        fn arbol_de_main(&self, _p: &str, _h: &str) -> Option<String> {
            None
        }
        fn asegurar(&mut self, _n: &str, _r: &[(String, Value)]) -> Result<(u64, String), Falla> {
            Err(Falla::Error("sin PR".into()))
        }
        fn comentar(&mut self, _p: &str, _pr: u64, _t: &str) -> Result<(), Falla> {
            Ok(())
        }
        fn cerrar_pr(&mut self, _p: &str, _pr: u64, _c: &str) -> Result<(), String> {
            Err("GH 503".to_string())
        }
    }
    let recibos = vec![("r9".to_string(), cerrada("r9", "closed"))];
    let mundo = RefCell::new(MundoFalla {
        base: Falso {
            abierta: Some(true),
            vacio: Some(true),
            ..Falso::default()
        },
    });
    let mut avisos = Vec::new();
    let salidas = PrQuieta::barrer(&recibos, &mundo, "claude", &mut avisos);
    assert!(salidas.is_empty(), "a failed close logs no success");
    assert_eq!(avisos.len(), 1);
    assert!(avisos[0].2.contains("no pudo cerrar la PR #7"));
    assert!(avisos[0].2.contains("GH 503"));
}

/// The quiet tope lives in `[topes]`: a custom `pr_quieta_min` shortens
/// the window.
#[test]
fn tope_configurable_en_minutos() {
    let mundo = || Falso {
        abierta: Some(true),
        rojo: true,
        tope_min: Some(5.0),
        ..Falso::default()
    };
    let (_, e) = correr(
        mundo(),
        "r1",
        entregado("r1", json!({})),
        AHORA,
        Efe::default(),
    );
    assert!(e.avisos.is_empty());
    let (_, e) = correr(mundo(), "r1", Value::Null, AHORA + 5.0 * 60.0 + 1.0, e);
    assert_eq!(e.avisos.len(), 1, "a 5 min tope fires at 5 min");
}

/// Forge-unknown receipts never notify and never close: fail closed.
#[test]
fn forja_desconocida_no_toca_nada() {
    let (_, e) = correr(
        Falso::default(),
        "r1",
        entregado("r1", json!({})),
        AHORA + QUIETA_S + 1.0,
        Efe::default(),
    );
    assert!(e.avisos.is_empty());
    assert!(e.recibos["r1"].get("pr_quieta").is_none());
    let recibos = vec![("r9".to_string(), cerrada("r9", "closed"))];
    let mundo = RefCell::new(Falso {
        abierta: None,
        vacio: Some(true),
        ..Falso::default()
    });
    let mut avisos = Vec::new();
    assert!(PrQuieta::barrer(&recibos, &mundo, "claude", &mut avisos).is_empty());
    assert!(avisos.is_empty());
}

/// Only receipts with a registered PR are watched: without `pr_head`
/// the rule does not apply.
#[test]
fn sin_pr_registrada_no_hay_marca() {
    let (_, e) = correr(
        Falso {
            abierta: Some(true),
            rojo: true,
            ..Falso::default()
        },
        "r1",
        entregado("r1", json!({"pr": 0, "pr_head": Value::Null})),
        AHORA + QUIETA_S + 1.0,
        Efe::default(),
    );
    assert!(e.avisos.is_empty());
    assert!(e.recibos["r1"].get("pr_quieta").is_none());
}

#[test]
fn marca_vence_una_vez_por_cabeza_y_paso() {
    // Quiet mark keys on (pr, head, paso); the same head and step past
    // the tope fires once, an answered mark never fires again.
    assert!(pr_quieta::misma_marca(
        &pr_quieta::marca_nueva(5, "h2", Paso::GateRojo, AHORA),
        5,
        "h2",
        Paso::GateRojo
    ));
    assert!(!pr_quieta::misma_marca(
        &pr_quieta::marca_nueva(5, "h2", Paso::GateRojo, AHORA),
        5,
        "h2",
        Paso::FirmaPedida
    ));
    let vieja = pr_quieta::marca_nueva(5, "h2", Paso::GateRojo, AHORA);
    assert!(!pr_quieta::vencida(
        &vieja,
        AHORA + QUIETA_S - 1.0,
        QUIETA_S
    ));
    assert!(pr_quieta::vencida(&vieja, AHORA + QUIETA_S + 1.0, QUIETA_S));
    let mut avisada = vieja.clone();
    avisada["avisado"] = json!(true);
    assert!(!pr_quieta::vencida(
        &avisada,
        AHORA + 10.0 * QUIETA_S,
        QUIETA_S
    ));
}
