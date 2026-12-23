//! RUST-65 criterion 1 (I5): for any sequence of rule outcomes, clock steps and
//! commits, the motor never leaves a non-final receipt waiting without an owner and
//! a deadline: a wait carries its next attempt (`proximo`), an exception carries
//! the notice that started its deadline (`avisado_ts`) and that notice was sent,
//! and after a failing pass no follow-up is overdue.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

use proptest::prelude::*;
use relay_engine::avanzar::{
    pasar, pm_de, vence_seguimiento, Contexto, Efectos, Falla, Proyecto, Regla,
};
use serde_json::{json, Value};

const TOPE: f64 = 1800.0;
const ID: &str = "T-1--PM-x--001";

#[derive(Debug, Clone)]
enum Salida {
    Hecho,
    NoAplica,
    Transitorio,
    Merge,
    Error(u8),
}

#[derive(Debug, Clone)]
struct Paso {
    salida: Salida,
    dt: f64,
    commit_nuevo: bool,
}

fn salida() -> impl Strategy<Value = Salida> {
    prop_oneof![
        Just(Salida::Hecho),
        Just(Salida::NoAplica),
        Just(Salida::Transitorio),
        Just(Salida::Merge),
        (0u8..3).prop_map(Salida::Error),
    ]
}

fn paso() -> impl Strategy<Value = Paso> {
    (salida(), 0.0f64..4000.0, proptest::bool::weighted(0.15)).prop_map(
        |(salida, dt, commit_nuevo)| Paso {
            salida,
            dt,
            commit_nuevo,
        },
    )
}

/// The rule answers what the step scripts.
struct Guion(Salida);

impl Regla for Guion {
    fn nombre(&self) -> &'static str {
        "registrar"
    }
    fn aplica(&mut self, _: &mut Contexto, _: &Value, _: &mut Value) -> Result<bool, Falla> {
        Ok(!matches!(self.0, Salida::NoAplica))
    }
    fn avanzar(&mut self, _: &mut Contexto, _: &Value, _: &mut Value) -> Result<(), Falla> {
        let espera = |tipo: &str| Falla::Espera {
            tipo: tipo.into(),
            de: json!(7),
            motivo: format!("{tipo} pendiente"),
        };
        match self.0 {
            Salida::Hecho | Salida::NoAplica => Ok(()),
            Salida::Transitorio => Err(espera("transitorio")),
            Salida::Merge => Err(espera("merge")),
            Salida::Error(n) => Err(Falla::Error(format!("rechazo {n}"))),
        }
    }
}

#[derive(Default)]
struct Efe {
    recibo: Value,
    avisos: Vec<String>,
}

impl Efectos for Efe {
    fn proyectar(
        &mut self,
        datos: &Value,
        campos: Value,
        quitar: &[&str],
    ) -> Result<Value, String> {
        let mut d = datos.clone();
        for (k, v) in campos.as_object().unwrap() {
            d[k] = v.clone();
        }
        for k in quitar {
            d.as_object_mut().unwrap().remove(*k);
        }
        self.recibo = d.clone();
        Ok(d)
    }
    fn avisar(&mut self, buzon: &str, _: &str, _: Option<&str>, _: &str) {
        self.avisos.push(buzon.to_string());
    }
    fn estado(&mut self, _: &str, _: &str) {}
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn i5_ningun_recibo_queda_sin_dueno_ni_vencimiento(pasos in proptest::collection::vec(paso(), 1..40)) {
        let entry = json!({"id": ID, "ticket": "T-1", "pm": "PM-x", "project": "/repo",
                           "branch": format!("dev/{ID}")});
        let entradas: BTreeMap<String, Value> = [(ID.to_string(), entry.clone())].into();
        let mut efe = Efe {
            recibo: json!({"id": ID, "project": "/repo", "status": "delivered", "commit": "c0"}),
            ..Efe::default()
        };
        let mut ahora = 1_000_000.0;
        let mut commits = 0;
        for p in &pasos {
            ahora += p.dt;
            if p.commit_nuevo {
                commits += 1;
                efe.recibo["commit"] = json!(format!("c{commits}"));
            }
            let recibos = vec![(ID.to_string(), efe.recibo.clone())];
            let mut regla = Guion(p.salida.clone());
            let mut reglas: [&mut dyn Regla; 1] = [&mut regla];
            {
                let mut ctx = Contexto { inbox: Path::new("/g/inbox"), ahora, po: "claude", efectos: &mut efe };
                pasar(&mut ctx, &recibos, &entradas, &|_| Proyecto { encendido: true, tope_s: TOPE }, &mut reglas);
            }
            let d = &efe.recibo;
            let estado = d.get("status").and_then(Value::as_str).unwrap_or("");
            prop_assert!(!relay_log::consultas::es_final(estado));
            // Owner: the PM of the request, the PO as fallback.
            prop_assert!(!pm_de(&entry, d, "claude").is_empty());
            if let Some(e) = d.get("espera").filter(|e| !e.is_null()) {
                let proximo = e.get("proximo").and_then(Value::as_f64);
                prop_assert!(proximo.is_some_and(f64::is_finite), "espera sin vencimiento: {d}");
            }
            if d.get("excepcion").is_some_and(|e| !e.is_null()) {
                prop_assert!(d.get("avisado_ts").and_then(Value::as_f64).is_some(), "excepción sin aviso: {d}");
                prop_assert!(!efe.avisos.is_empty(), "excepción sin dueño avisado: {d}");
                if matches!(p.salida, Salida::Error(_)) {
                    prop_assert!(!vence_seguimiento(d, ahora, TOPE), "seguimiento vencido tras la pasada: {d}");
                }
            }
        }
    }
}
