//! ENCARGO-RESUELTO-AL-ENTREGAR: the `resume:*` notice a stopped pedido gets
//! stops being pending in the PM's mailbox once the pedido is no longer
//! stopped (here: it delivers).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use relay_engine::avanzar::{pasar, Contexto, Efectos, Proyecto, Regla};
use relay_engine::reglas::Reanudar;
use relay_engine_entrega::testkit::FakeWorld;
use relay_notify::mailbox::{Mailbox, SendRequest};
use serde_json::{json, Value};

const AHORA: f64 = 1_000_000.0;
const TOPE: f64 = 900.0;
const CUANDO: &str = "2026-12-19 10:00 +0000";

/// The motor's writes over one real inbox: receipts in memory, notices
/// through the same mailbox path the daemon uses.
struct Efe {
    inbox: PathBuf,
    recibos: BTreeMap<String, Value>,
}

impl Efe {
    fn new(inbox: PathBuf) -> Self {
        Self {
            inbox,
            recibos: BTreeMap::new(),
        }
    }

    /// The receipt as the next pass reads it (delivery updates it in place
    /// like the projection does).
    fn entregar(&mut self, id: &str, commit: &str) {
        let datos = self.recibos.get_mut(id).expect("receipt");
        datos["status"] = json!("delivered");
        datos["commit"] = json!(commit);
    }
}

impl Efectos for Efe {
    fn proyectar(
        &mut self,
        datos: &Value,
        campos: Value,
        quitar: &[&str],
    ) -> Result<Value, String> {
        let id = datos["id"].as_str().expect("id").to_string();
        let mut actual = self
            .recibos
            .get(&id)
            .cloned()
            .unwrap_or_else(|| datos.clone());
        let m = actual.as_object_mut().expect("object");
        for k in quitar {
            m.remove(*k);
        }
        for (k, v) in campos.as_object().expect("fields") {
            m.insert(k.clone(), v.clone());
        }
        self.recibos.insert(id, actual.clone());
        Ok(actual)
    }

    fn avisar(&mut self, buzon: &str, ticket: &str, hecho: Option<&str>, texto: &str) {
        Mailbox::new(&self.inbox, buzon)
            .expect("mailbox")
            .send(&SendRequest {
                sender: "motor",
                text: texto,
                when: CUANDO,
                ticket,
                event: hecho,
            })
            .expect("notice sent");
    }

    fn estado(&mut self, _ticket: &str, _texto: &str) {}
}

fn entrada(id: &str) -> Value {
    json!({"id": id, "ticket": "T-1", "pm": "PM-x", "project": "/repo",
           "branch": format!("dev/{id}"), "base": "abc"})
}

fn detenido(id: &str) -> Value {
    json!({"id": id, "project": "/repo", "status": "lanzado", "session": null,
           "ticket": "T-1", "created": AHORA - 4000.0})
}

/// One motor pass over the receipt `id` as `efe` holds it now.
fn correr(efe: &mut Efe, id: &str) {
    let inbox = efe.inbox.clone();
    let recibos = vec![(id.to_string(), efe.recibos[id].clone())];
    let mut entradas = BTreeMap::new();
    entradas.insert(id.to_string(), entrada(id));
    let mundo = FakeWorld {
        stop_timeout_s: TOPE,
        ..Default::default()
    };
    let celda = std::cell::RefCell::new(mundo);
    let mut ctx = Contexto {
        inbox: &inbox,
        ahora: AHORA,
        po: "claude",
        efectos: efe,
    };
    let mut reanudar = Reanudar::new(&celda);
    let mut reglas: [&mut dyn Regla; 1] = [&mut reanudar];
    pasar(
        &mut ctx,
        &recibos,
        &entradas,
        &|_| Proyecto {
            encendido: true,
            tope_s: TOPE,
        },
        &mut reglas,
    );
}

fn mensajes(inbox: &Path) -> Vec<relay_notify::format::Message> {
    Mailbox::new(inbox, "PM-x")
        .expect("mailbox")
        .messages()
        .expect("messages")
}

#[test]
fn a_delivered_pedido_resolves_its_resume_notice_by_key_and_leaves_another_order_untouched() {
    let dir = tempfile::tempdir().expect("tempdir");
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    let mut efe = Efe::new(inbox.clone());
    efe.recibos.insert("r1".into(), detenido("r1"));

    // Stopped: the PM gets the resume encargo and it is pending.
    correr(&mut efe, "r1");
    let avisos = mensajes(&inbox);
    assert_eq!(avisos.len(), 1, "one resume notice: {avisos:?}");
    assert!(avisos[0].unread(), "the resume encargo is pending");
    assert!(
        avisos[0].text.contains("pedido detenido") && avisos[0].text.contains("r1"),
        "{}",
        avisos[0].text
    );
    let de_r1 = avisos[0].id.clone();

    // Another order of the same ticket, with the same text on purpose: only
    // its key differs, so retiring by text would take it down too.
    let de_r2 = Mailbox::new(&inbox, "PM-x")
        .expect("mailbox")
        .send(&SendRequest {
            sender: "motor",
            text: &avisos[0].text,
            when: CUANDO,
            ticket: "T-1",
            event: Some("resume:sin-causa:r2"),
        })
        .expect("other notice")
        .id;

    // The pedido delivers: its encargo no longer applies and must stop
    // being pending in the PM's mailbox, while the other order's stays.
    efe.entregar("r1", "c1");
    correr(&mut efe, "r1");
    let avisos = mensajes(&inbox);
    assert_eq!(avisos.len(), 2, "no new notice: {avisos:?}");
    let r1 = avisos.iter().find(|m| m.id == de_r1).expect("r1 notice");
    assert!(
        !r1.unread(),
        "the delivered pedido left its resume encargo pending: {}",
        r1.text
    );
    let r2 = avisos.iter().find(|m| m.id == de_r2).expect("r2 notice");
    assert!(
        r2.unread(),
        "another order's notice was retired by its text: {}",
        r2.text
    );
}
