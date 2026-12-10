//! DELIVER-NATIVE-UNBLOCK, engine side: the `Reglas` re-check of a `queued`
//! delivery (C3, second half) and the delivery of a `blocked` request once
//! its authorization is granted (C4). All decisions run through doubles;
//! no session is ever launched.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;

use relay_engine::avanzar::{pasar, Contexto, Efectos, Falla, Proyecto, Regla};
use relay_engine::reglas::{EntregaAutorizada, Mundo, Reglas, RevisionReglas};
use serde_json::{json, Value};

const AHORA: f64 = 1_000_000.0;

#[derive(Default)]
struct Efe {
    recibos: BTreeMap<String, Value>,
    avisos: Vec<(String, String, String)>,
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
    fn estado(&mut self, _ticket: &str, _texto: &str) {}
}

#[derive(Default)]
struct Falso {
    llamadas: Vec<String>,
    reanudadas: Vec<String>,
    sesion_consultada: Cell<bool>,
    revision: Option<Result<RevisionReglas, String>>,
    encoladas: Vec<String>,
    concedida: Option<Option<String>>,
}

impl Mundo for Falso {
    fn relay(&mut self, args: &[&str]) -> Result<String, Falla> {
        self.llamadas.push(args.join(" "));
        Ok(String::new())
    }
    fn sesion_viva(&self, _datos: &Value) -> bool {
        self.sesion_consultada.set(true);
        false
    }
    fn tope_detenido_s(&self, _p: &str) -> f64 {
        1800.0
    }
    fn reanudar(&mut self, sesion: &str, _texto: &str) -> bool {
        self.reanudadas.push(sesion.into());
        false
    }
    fn tope_gate_s(&self, _p: &str) -> f64 {
        900.0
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
        None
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
    fn asegurar(&mut self, nombre: &str, _r: &[(String, Value)]) -> Result<(u64, String), Falla> {
        self.llamadas.push(format!("asegurar {nombre}"));
        Err(Falla::Error("sin PR".into()))
    }
    fn comentar(&mut self, _p: &str, _pr: u64, _texto: &str) -> Result<(), Falla> {
        Ok(())
    }
    fn cerrar_pr(&mut self, _p: &str, _pr: u64, _c: &str) -> Result<(), String> {
        Ok(())
    }
    fn reglas_entrega(
        &mut self,
        _p: &str,
        _b: &str,
        head: &str,
        _d: &str,
    ) -> Result<RevisionReglas, String> {
        self.llamadas.push(format!("reglas_entrega {head}"));
        self.revision.clone().expect("revision sin programar")
    }
    fn encolar_gate(
        &mut self,
        _inbox: &Path,
        _entry: &Value,
        datos: &Value,
    ) -> Result<String, String> {
        let head = datos
            .get("commit")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.encoladas.push(head);
        Ok("fila-1".into())
    }
    fn autorizacion_concedida(
        &mut self,
        _inbox: &Path,
        tipo: &str,
        head: &str,
        _pr: Option<u64>,
    ) -> Option<String> {
        self.llamadas
            .push(format!("autorizacion_concedida {tipo} {head}"));
        self.concedida.clone().expect("concesión sin programar")
    }
}

fn entrada(id: &str) -> Value {
    json!({"id": id, "ticket": "T-1", "pm": "PM-x", "project": "/repo",
           "branch": format!("dev/{id}"), "base": "abc", "directory": "/wt"})
}

fn correr(mundo: Falso, id: &str, datos: Value, ahora: f64) -> (Falso, Efe) {
    let mut efe = Efe::default();
    efe.recibos.insert(id.to_string(), datos.clone());
    let recibos = vec![(id.to_string(), datos)];
    let mut entradas = BTreeMap::new();
    entradas.insert(id.to_string(), entrada(id));
    let celda = RefCell::new(mundo);
    {
        let mut ctx = Contexto {
            inbox: Path::new("/g/inbox"),
            ahora,
            po: "claude",
            efectos: &mut efe,
        };
        let mut reglas = Reglas { mundo: &celda };
        let mut autorizada = EntregaAutorizada { mundo: &celda };
        let mut lista: [&mut dyn Regla; 2] = [&mut reglas, &mut autorizada];
        pasar(
            &mut ctx,
            &recibos,
            &entradas,
            &|_| Proyecto {
                encendido: true,
                tope_s: 900.0,
            },
            &mut lista,
        );
    }
    (celda.into_inner(), efe)
}

fn recibo(id: &str, extra: Value) -> Value {
    let mut d = json!({"id": id, "project": "/repo"});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    d
}

// ---------------------------------------------------------------- C3: re-check

#[test]
fn queued_rules_pass_enqueues_the_gate() {
    // DELIVER-NATIVE-UNBLOCK C3: re-run passes → delivered path (gate
    // enqueued, receipt `en_gate`), never skipped.
    let m = Falso {
        revision: Some(Ok(RevisionReglas::Pasa)),
        ..Falso::default()
    };
    let (m, e) = correr(
        m,
        "r1",
        recibo("r1", json!({"status": "queued", "commit": "c1"})),
        AHORA,
    );
    assert_eq!(m.encoladas, vec!["c1".to_string()]);
    assert_eq!(e.recibos["r1"]["status"], "en_gate");
    assert_eq!(e.recibos["r1"]["commit"], "c1");
    assert!(
        e.avisos.is_empty(),
        "el dev ya se fue con queued: sin aviso"
    );
    assert!(m.reanudadas.is_empty());
}

#[test]
fn queued_rules_timeout_stays_queued_without_a_gate() {
    // DELIVER-NATIVE-UNBLOCK C3: a timeout is not a red — the receipt stays
    // `queued` under a quiet transient wait and the next tick re-runs.
    let m = Falso {
        revision: Some(Ok(RevisionReglas::Expiro)),
        ..Falso::default()
    };
    let (m, e) = correr(
        m,
        "r1",
        recibo("r1", json!({"status": "queued", "commit": "c1"})),
        AHORA,
    );
    assert!(m.encoladas.is_empty());
    assert_eq!(e.recibos["r1"]["status"], "queued");
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "transitorio");
    assert!(e.avisos.is_empty());
}

// ------------------------------------------------- C4: delivery on grant

#[test]
fn blocked_granted_is_delivered_with_the_authorization_and_no_session() {
    // DELIVER-NATIVE-UNBLOCK C4: granted `candados-ok` for the blocked head
    // delivers it with that authorization; no new session is launched.
    let m = Falso {
        concedida: Some(Some("M-12: candados-ok".into())),
        ..Falso::default()
    };
    let (m, e) = correr(
        m,
        "r1",
        recibo(
            "r1",
            json!({"status": "blocked", "commit": "h1",
                   "espera_autorizacion": "candados-ok", "pr": 7}),
        ),
        AHORA,
    );
    assert_eq!(e.recibos["r1"]["status"], "delivered");
    assert_eq!(e.recibos["r1"]["commit"], "h1");
    assert_eq!(e.recibos["r1"]["autorizacion"], "M-12: candados-ok");
    assert_eq!(e.avisos.len(), 1, "el PM recibe el aviso habitual");
    assert_eq!(e.avisos[0].0, "PM-x");
    assert!(
        e.avisos[0].2.contains("[listo] T-1 h1"),
        "{}",
        e.avisos[0].2
    );
    assert!(e.avisos[0].2.contains("candados-ok"), "{}", e.avisos[0].2);
    assert!(m.reanudadas.is_empty(), "sin sesión nueva");
    assert!(
        !m.llamadas
            .iter()
            .any(|l| !l.starts_with("autorizacion_concedida")),
        "solo se consulta la concesión: {:?}",
        m.llamadas
    );
    assert!(
        !m.sesion_consultada.get(),
        "ni siquiera se mira si hay sesión viva"
    );
}

#[test]
fn blocked_without_grant_waits_quietly() {
    // DELIVER-NATIVE-UNBLOCK C4: no grant yet — the receipt stays `blocked`
    // under a quiet wait, the next tick re-checks.
    let m = Falso {
        concedida: Some(None),
        ..Falso::default()
    };
    let (m, e) = correr(
        m,
        "r1",
        recibo(
            "r1",
            json!({"status": "blocked", "commit": "h1",
                   "espera_autorizacion": "candados-ok", "pr": 7}),
        ),
        AHORA,
    );
    assert_eq!(e.recibos["r1"]["status"], "blocked");
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "autorizacion");
    assert!(e.avisos.is_empty());
    assert!(m.reanudadas.is_empty());
}

#[test]
fn only_the_delivery_own_blocked_receipt_qualifies() {
    use relay_engine::reacciones::{entrega_bloqueada, revision_reglas};
    assert!(entrega_bloqueada(
        &json!({"status": "blocked", "commit": "h", "espera_autorizacion": "candados-ok"})
    ));
    for d in [
        json!({"status": "blocked", "espera_autorizacion": "candados-ok"}),
        json!({"status": "blocked", "commit": "h"}),
        json!({"status": "blocked", "commit": "", "espera_autorizacion": "candados-ok"}),
        json!({"status": "delivered", "commit": "h", "espera_autorizacion": "candados-ok"}),
        json!({"status": "queued", "commit": "h"}),
    ] {
        assert!(!entrega_bloqueada(&d), "{d}");
    }
    assert!(revision_reglas(&json!({"status": "queued", "commit": "h"})));
    assert!(!revision_reglas(&json!({"status": "queued"})));
}
