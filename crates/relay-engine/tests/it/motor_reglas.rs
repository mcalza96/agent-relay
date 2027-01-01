//! RUST-65 C: the motor rules (`registrar`, `resume`) and their
//! shared machinery, over a fake world and fake effects.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use relay_engine::avanzar::{pasar, Contexto, Efectos, Falla, Proyecto, Regla};
use relay_engine::reglas::{
    merge_del_dueno, Reanudar, Registrar, MARCA_FIRMA_GITHUB, MARCA_RECHAZO_GITHUB, MARCA_REGISTRO,
};
use relay_engine_entrega::testkit::FakeWorld;
use serde_json::{json, Value};

const AHORA: f64 = 1_000_000.0;
const TOPE: f64 = 900.0;

#[derive(Default)]
struct Efe {
    recibos: BTreeMap<String, Value>,
    avisos: Vec<(String, String, String)>,
    /// Fact of each notice, the key the mailbox drops repeats by.
    hechos: Vec<String>,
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
    fn avisar(&mut self, buzon: &str, ticket: &str, hecho: Option<&str>, texto: &str) {
        self.hechos.push(hecho.unwrap_or(texto).into());
        self.avisos
            .push((buzon.into(), ticket.into(), texto.into()));
    }
    fn estado(&mut self, _ticket: &str, texto: &str) {
        self.estados.push(texto.into());
    }
}

fn entrada(id: &str, extra: Value) -> Value {
    let mut e = json!({"id": id, "ticket": "T-1", "pm": "PM-x", "project": "/repo",
                       "branch": format!("dev/{id}"), "base": "abc"});
    for (k, v) in extra.as_object().unwrap() {
        e[k] = v.clone();
    }
    e
}

fn recibo(id: &str, extra: Value) -> Value {
    let mut d = json!({"id": id, "project": "/repo", "status": "delivered", "commit": "c1"});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    d
}

/// One pass with both rules; returns the effects.
fn correr(
    mundo: FakeWorld,
    recibos: Vec<(String, Value)>,
    entradas: Vec<(String, Value)>,
    ahora: f64,
    efe: Efe,
) -> (FakeWorld, Efe) {
    let mut efe = efe;
    for (id, d) in &recibos {
        efe.recibos.entry(id.clone()).or_insert_with(|| d.clone());
    }
    let recibos: Vec<(String, Value)> = recibos
        .into_iter()
        .map(|(id, _)| (id.clone(), efe.recibos[&id].clone()))
        .collect();
    let entradas: BTreeMap<String, Value> = entradas.into_iter().collect();
    // Same ticket index production builds from the launch log.
    let tickets = relay_engine_motor::motor_real::tickets_por_id(&entradas);
    let celda = RefCell::new(mundo);
    {
        let mut ctx = Contexto {
            inbox: Path::new("/g/inbox"),
            ahora,
            po: "claude",
            efectos: &mut efe,
        };
        let mut r = Registrar::new(&celda, &recibos, &tickets);
        let mut s = Reanudar::new(&celda);
        let mut reglas: [&mut dyn Regla; 2] = [&mut r, &mut s];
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
    (celda.into_inner(), efe)
}

/// Mundo con el libro del gate vacío (no ilegible), como el doble anterior.
fn mundo() -> FakeWorld {
    FakeWorld {
        gates: Some(Vec::new()),
        ..FakeWorld::default()
    }
}

/// A world whose PR is open and whose `registrar-pr` refuses with `motivo`.
fn rechaza_registro(motivo: &str) -> FakeWorld {
    FakeWorld {
        secured: Some((42, "f00d".into())),
        responses: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Error(motivo.into())),
        )],
        ..mundo()
    }
}

fn uno(id: &str, d: Value) -> Vec<(String, Value)> {
    vec![(id.to_string(), d)]
}

// ------------------------------------------------------------------ machinery

#[test]
fn motor_apagado_final_retenido_o_sin_lanzamiento_no_tocan_el_recibo() {
    let entradas = vec![("r1".to_string(), entrada("r1", json!({})))];
    for d in [
        recibo("r1", json!({"status": "closed"})),
        recibo("r1", json!({"retenido": "motivo"})),
    ] {
        let (m, e) = correr(
            mundo(),
            uno("r1", d),
            entradas.clone(),
            AHORA,
            Efe::default(),
        );
        assert!(m.calls.is_empty());
        assert!(e.avisos.is_empty());
    }
    let (m, _) = correr(
        mundo(),
        uno("r1", recibo("r1", json!({}))),
        vec![],
        AHORA,
        Efe::default(),
    );
    assert!(m.calls.is_empty(), "sin lanzamiento no se toca");
    // Encendido apagado.
    let mut efe = Efe::default();
    let recibos = uno("r1", recibo("r1", json!({})));
    let ent: BTreeMap<String, Value> = entradas.into_iter().collect();
    let celda = RefCell::new(mundo());
    let mut ctx = Contexto {
        inbox: Path::new("/g/inbox"),
        ahora: AHORA,
        po: "claude",
        efectos: &mut efe,
    };
    let mut i = Reanudar::new(&celda);
    let cambio = pasar(
        &mut ctx,
        &recibos,
        &ent,
        &|_| Proyecto {
            encendido: false,
            tope_s: TOPE,
        },
        &mut [&mut i],
    );
    assert!(!cambio.avance);
    assert!(celda.borrow().calls.is_empty());
}

/// CAUSAS-Y-DESCARTE: a `sin_diff` delivery never opens a PR; the pass
/// leaves it for the reconciler, which closes it after the dev ends.
#[test]
fn un_recibo_sin_diff_no_abre_pr() {
    let (m, _) = correr(
        FakeWorld {
            secured: Some((42, "f00d".into())),
            ..mundo()
        },
        uno("r1", recibo("r1", json!({"sin_diff": true}))),
        vec![("r1".to_string(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(m.calls.is_empty(), "sin PR para un sin_diff: {:?}", m.calls);
}

#[test]
fn excepcion_avisa_una_vez_por_regla_y_commit() {
    let correr_una = |efe: Efe| {
        correr(
            rechaza_registro("conflicto al registrar"),
            uno("r1", recibo("r1", json!({}))),
            vec![("r1".into(), entrada("r1", json!({})))],
            AHORA,
            efe,
        )
        .1
    };
    let e = correr_una(Efe::default());
    assert_eq!(e.avisos.len(), 1);
    assert_eq!(e.avisos[0].0, "PM-x");
    assert!(e.avisos[0]
        .2
        .contains("el motor no pudo aplicar registrar a r1: conflicto al registrar"));
    assert_eq!(e.recibos["r1"]["excepcion"]["regla"], "registrar");
    // Same commit: pending on the PM, the rule is skipped and nothing repeats.
    let e = correr_una(e);
    assert_eq!(e.avisos.len(), 1);
}

#[test]
fn excepcion_se_limpia_cuando_cambia_el_commit() {
    let mut efe = Efe::default();
    efe.recibos.insert(
        "r1".into(),
        recibo(
            "r1",
            json!({"commit": "c2",
        "excepcion": {"regla": "registrar", "motivo": "x", "commit": "c1"}, "avisado_ts": 1.0}),
        ),
    );
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        ..mundo()
    };
    let (m, e) = correr(
        m,
        uno("r1", Value::Null),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        efe,
    );
    assert!(e.recibos["r1"].get("excepcion").is_none());
    assert!(e.recibos["r1"].get("avisado_ts").is_none());
    assert_eq!(
        m.calls,
        vec![
            "asegurar r1",
            "dev_worktree registrar-pr /g/inbox --pedido r1 --pr 42 --sha f00d",
        ]
    );
}

#[test]
fn seguimiento_recuerda_al_pm_y_luego_escala_al_po() {
    let base = recibo(
        "r1",
        json!({"excepcion": {"regla": "registrar", "motivo": "conflicto", "commit": "c1"},
        "avisado_ts": AHORA - TOPE - 1.0}),
    );
    let mundo = || rechaza_registro("conflicto");
    let ent = vec![("r1".into(), entrada("r1", json!({})))];
    let (_, e) = correr(mundo(), uno("r1", base), ent.clone(), AHORA, Efe::default());
    assert_eq!(e.avisos.len(), 1, "un recordatorio");
    assert_eq!(e.avisos[0].0, "PM-x");
    assert!(e.recibos["r1"].get("recordado_ts").is_some());
    let (_, e) = correr(
        mundo(),
        uno("r1", Value::Null),
        ent.clone(),
        AHORA + TOPE + 2.0,
        e,
    );
    assert_eq!(e.avisos.len(), 2);
    assert_eq!(e.avisos[1].0, "claude", "escala al PO");
    assert!(e.avisos[1].2.contains("sin acción tras recordatorio"));
    let (_, e) = correr(mundo(), uno("r1", Value::Null), ent, AHORA + 5.0 * TOPE, e);
    assert_eq!(e.avisos.len(), 2, "nunca se repite");
}

/// The mailbox keeps one notice per fact: a second refusal of the same order
/// on a new commit, its reminder and its escalation are four facts, so none
/// of them is dropped as a repeat of the first notice.
#[test]
fn each_refused_commit_and_each_follow_up_is_its_own_fact() {
    let ent = vec![("r1".into(), entrada("r1", json!({})))];
    let paso = |cambio: Value, ahora: f64, e: Efe| {
        correr(
            rechaza_registro("conflicto"),
            uno("r1", cambio),
            ent.clone(),
            ahora,
            e,
        )
        .1
    };
    let mut e = paso(recibo("r1", json!({})), AHORA, Efe::default());
    // The retry rebuilds the receipt and delivers another commit.
    e.recibos
        .insert("r1".into(), recibo("r1", json!({"commit": "c2"})));
    for vuelta in 0..3 {
        e = paso(
            Value::Null,
            AHORA + f64::from(vuelta) * (TOPE + 1.0) + 1.0,
            e,
        );
    }
    assert_eq!(
        e.hechos,
        [
            "motor:registrar:r1@c1",
            "motor:registrar:r1@c2",
            "motor:registrar:r1@c2#reminder",
            "motor:registrar:r1@c2#escalation",
        ]
    );
}

#[test]
fn transitorio_reintenta_con_espaciado_y_tras_el_tope_es_excepcion() {
    let mundo = || FakeWorld {
        secured: Some((42, "f00d".into())),
        responses: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Espera {
                tipo: "transitorio".into(),
                de: Value::Null,
                motivo: "timeout".into(),
            }),
        )],
        ..mundo()
    };
    let ent = vec![("r1".into(), entrada("r1", json!({})))];
    let (_, mut e) = correr(
        mundo(),
        uno("r1", recibo("r1", json!({}))),
        ent.clone(),
        AHORA,
        Efe::default(),
    );
    assert_eq!(e.recibos["r1"]["espera"]["proximo"], AHORA + 60.0);
    // Before `proximo`, the rule is skipped.
    let (m, e2) = correr(
        mundo(),
        uno("r1", Value::Null),
        ent.clone(),
        AHORA + 30.0,
        e,
    );
    assert!(m.calls.is_empty());
    e = e2;
    let mut t = AHORA;
    for (n, espaciado) in [(2u64, 120.0), (3, 240.0)] {
        t += 1000.0;
        let (_, e2) = correr(mundo(), uno("r1", Value::Null), ent.clone(), t, e);
        e = e2;
        assert_eq!(e.recibos["r1"]["espera"]["intentos"], n);
        assert_eq!(e.recibos["r1"]["espera"]["proximo"], t + espaciado);
    }
    let (_, e) = correr(mundo(), uno("r1", Value::Null), ent, t + 1000.0, e);
    assert!(e.recibos["r1"].get("espera").is_none());
    assert!(e.recibos["r1"]["excepcion"]["motivo"]
        .as_str()
        .unwrap()
        .contains("fallo transitorio tras 4 intentos"));
    assert_eq!(e.avisos.len(), 1);
}

// ------------------------------------------------------------------ registrar

#[test]
fn registrar_abre_y_registra_la_pr_de_un_pedido_sin_linea() {
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        ..mundo()
    };
    let (m, _) = correr(
        m,
        uno("r1", recibo("r1", json!({}))),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(
        m.calls,
        vec![
            "asegurar r1",
            "dev_worktree registrar-pr /g/inbox --pedido r1 --pr 42 --sha f00d",
        ]
    );
}

/// An own request has no worktree and `registrar-pr --pedido-propio`
/// records its PR right after the delivery: the motor never registers it,
/// even in the instant the receipt is delivered without `pr` (M-19541).
#[test]
fn registrar_no_toca_un_pedido_propio_entregado_sin_pr() {
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        ..mundo()
    };
    let (m, e) = correr(
        m,
        uno("PO-1", recibo("PO-1", json!({"propio": "claude"}))),
        vec![("PO-1".into(), entrada("PO-1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(m.calls.is_empty(), "{:?}", m.calls);
    assert!(e.avisos.is_empty());
}

#[test]
fn registrar_con_rechazo_sin_linea_sugiere_reubicar_y_avisa_una_vez() {
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        responses: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Error("rojo-sin-fix.".into())),
        )],
        ..mundo()
    };
    let (_, e) = correr(
        m,
        uno("r1", recibo("r1", json!({}))),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    let motivo = e.recibos["r1"]["excepcion"]["motivo"].as_str().unwrap();
    assert!(motivo.starts_with("rojo-sin-fix."));
    assert!(motivo.contains("relay dev_worktree reubicar /g/inbox --pedido r1"));
    assert_eq!(e.avisos.len(), 1);
}

#[test]
fn sha_revisado_distinto_es_reintentable_y_no_despierta_al_pm() {
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        responses: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Error(
                "el SHA revisado no corresponde al head real del PR".into(),
            )),
        )],
        ..mundo()
    };
    let (_, e) = correr(
        m,
        uno("r1", recibo("r1", json!({}))),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(e.recibos["r1"].get("excepcion").is_some());
    assert!(e.avisos.is_empty());
}

/// CAUSAS-Y-DESCARTE (13:02): when registration refuses the reviewed SHA
/// as stale against the real PR head, the motor re-reads the head after
/// its own push and retries once with the fresh head.
#[test]
fn un_sha_revisado_viejo_se_reintenta_con_el_head_real() {
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        head: Some("freshhead".into()),
        responses: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Error(
                "el SHA revisado no corresponde al head real del PR".into(),
            )),
        )],
        ..mundo()
    };
    let (m, e) = correr(
        m,
        uno("r1", recibo("r1", json!({}))),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(e.recibos["r1"].get("excepcion").is_some());
    let intentos: Vec<&String> = m
        .calls
        .iter()
        .filter(|c| c.contains("dev_worktree registrar-pr"))
        .collect();
    assert_eq!(intentos.len(), 2, "calls: {:?}", m.calls);
    assert!(intentos[0].contains("--sha f00d"), "{}", intentos[0]);
    assert!(
        intentos[1].contains("--sha freshhead"),
        "el reintento usa el head leído tras el empuje: {}",
        intentos[1]
    );
}

#[test]
fn registrar_cierra_la_pr_del_intento_reemplazado() {
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        open: Some(true),
        ..mundo()
    };
    let recibos = vec![
        (
            "r0".to_string(),
            recibo(
                "r0",
                json!({"status": "superseded", "superseded_by": "r1", "ticket": "T-1", "pr": 40}),
            ),
        ),
        ("r1".to_string(), recibo("r1", json!({"ticket": "T-1"}))),
    ];
    let (m, _) = correr(
        m,
        recibos,
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(m.closed, vec![40]);
}

#[test]
fn pr_quieta_sin_gate_vigente_se_re_registra_con_el_head_real() {
    let d = recibo("r1", json!({"pr": 5, "pr_head": "h2", "commit": "h1"}));
    let m = FakeWorld {
        head: Some("h2".into()),
        ..mundo()
    };
    let (m, e) = correr(
        m,
        uno("r1", d.clone()),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(
        m.calls,
        vec!["dev_worktree registrar-pr /g/inbox --pedido r1 --pr 5 --sha h2"]
    );
    assert_eq!(e.recibos["r1"][MARCA_REGISTRO], AHORA);
    // Within the window of the mark, nothing repeats.
    let (m, _) = correr(
        FakeWorld {
            head: Some("h2".into()),
            ..mundo()
        },
        uno("r1", Value::Null),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA + 10.0,
        e,
    );
    assert!(m.calls.is_empty());
    // A recent green gate row over the head is a running gate: no re-register.
    let m = FakeWorld {
        head: Some("h2".into()),
        gates: Some(vec![
            json!({"sha": "h2", "resultado": "ok", "fin_ts": AHORA - 5.0}),
        ]),
        ..mundo()
    };
    let (m, _) = correr(
        m,
        uno("r1", d.clone()),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(m.calls.is_empty());
    // An old row only counts if its tree is today's fusion tree.
    let m = FakeWorld {
        head: Some("h2".into()),
        tree: Some("t1".into()),
        gates: Some(vec![
            json!({"sha": "h2", "resultado": "ok", "fin_ts": AHORA - 5000.0, "tree": "t1"}),
        ]),
        ..mundo()
    };
    let (m, _) = correr(
        m,
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(m.calls.is_empty());
}

fn conversacion(autor: &str, cuando: &str) -> (Value, Value) {
    (
        json!([{"body": " /merge\n", "user": {"login": autor}, "created_at": cuando,
                "html_url": "https://github.com/o/r/pull/5#issuecomment-1"}]),
        json!([{"commit": {"committer": {"date": "2026-12-06T10:00:00Z"}}}]),
    )
}

#[test]
fn merge_del_dueno_exige_cuerpo_autor_fecha_y_url() {
    let (c, k) = conversacion("O", "2026-12-06T11:00:00Z");
    assert_eq!(
        merge_del_dueno(&c, &k, "o").as_deref(),
        Some("https://github.com/o/r/pull/5#issuecomment-1")
    );
    let (c, k) = conversacion("otro", "2026-12-06T11:00:00Z");
    assert_eq!(merge_del_dueno(&c, &k, "o"), None);
    let (c, k) = conversacion("o", "2026-12-06T09:00:00Z");
    assert_eq!(
        merge_del_dueno(&c, &k, "o"),
        None,
        "anterior al último commit"
    );
    let c = json!([{"body": "/merge please", "user": {"login": "o"}, "created_at": "2026-12-06T11:00:00Z", "html_url": "https://x"}]);
    assert_eq!(merge_del_dueno(&c, &k, "o"), None);
    let c = json!([{"body": "/merge", "user": {"login": "o"}, "created_at": "2026-12-06T11:00:00Z", "html_url": "http://x"}]);
    assert_eq!(merge_del_dueno(&c, &k, "o"), None);
    assert_eq!(
        merge_del_dueno(&json!(["raro"]), &k, "o"),
        None,
        "duda: fail closed"
    );
}

fn con_merge(m: FakeWorld) -> FakeWorld {
    FakeWorld {
        conversation: Some(conversacion("o", "2026-12-06T11:00:00Z")),
        open: Some(true),
        ..m
    }
}

fn recibo_registrado() -> Value {
    recibo(
        "r1",
        json!({"pr": 5, "pr_head": "c1", "pr_repo": "o/r", "ticket": "T-1"}),
    )
}

#[test]
fn merge_desde_github_sin_firma_pide_la_firma_al_po_una_vez() {
    let ent = vec![("r1".into(), entrada("r1", json!({})))];
    let (m, e) = correr(
        con_merge(mundo()),
        uno("r1", recibo_registrado()),
        ent.clone(),
        AHORA,
        Efe::default(),
    );
    assert!(!m.calls.iter().any(|l| l.contains("mergear")));
    assert_eq!(e.avisos.len(), 1);
    assert_eq!(e.avisos[0].0, "claude");
    assert!(e.avisos[0]
        .2
        .contains("relay dev_worktree aprobar /g/inbox --pr 5 --sha c1"));
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "firma");
    assert!(e.recibos["r1"].get(MARCA_FIRMA_GITHUB).is_some());
    let (_, e) = correr(
        con_merge(mundo()),
        uno("r1", Value::Null),
        ent,
        AHORA + 700.0,
        e,
    );
    assert_eq!(e.avisos.len(), 1, "la firma se pide una vez");
}

#[test]
fn merge_desde_github_no_lee_la_conversacion_de_una_pr_cerrada() {
    let firma = json!({"pr": 5, "sha": "c1", "por": "po", "nota": "/merge https://github.com/o/r/pull/5#issuecomment-1"});
    let m = FakeWorld {
        open: Some(false),
        signatures: vec![firma],
        ..con_merge(mundo())
    };
    let (m, _) = correr(
        m,
        uno("r1", recibo_registrado()),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(m.reads.get(), 0, "a closed PR costs no GitHub call");
    assert!(!m.calls.iter().any(|l| l.contains("mergear")));
}

#[test]
fn merge_desde_github_firmado_deja_el_encolado_al_drenador() {
    let firma = json!({"pr": 5, "sha": "c1", "por": "po", "nota": "/merge https://github.com/o/r/pull/5#issuecomment-1"});
    let m = con_merge(FakeWorld {
        signatures: vec![firma],
        ..mundo()
    });
    let (m, _) = correr(
        m,
        uno("r1", recibo_registrado()),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    // FLUJO-COLA-AL-MOTOR: the signature wakes the drainer; the rule enqueues nothing.
    assert!(
        !m.calls.iter().any(|l| l.contains("mergear")),
        "{:?}",
        m.calls
    );
}

#[test]
fn merge_desde_github_en_rojo_comenta_una_vez_y_espera() {
    let firma = json!({"pr": 5, "sha": "c1", "por": "tecnica", "nota": "https://github.com/o/r/pull/5#issuecomment-1"});
    let mundo = || {
        con_merge(FakeWorld {
            signatures: vec![firma.clone()],
            gates: Some(vec![json!({"sha": "f1", "head": "c1", "resultado": "rojo",
                               "detalle": "gate rojo: test_x"})]),
            ..mundo()
        })
    };
    let ent = vec![("r1".into(), entrada("r1", json!({})))];
    let (m, e) = correr(
        mundo(),
        uno("r1", recibo_registrado()),
        ent.clone(),
        AHORA,
        Efe::default(),
    );
    assert_eq!(m.comments.len(), 1);
    assert!(m.comments[0].contains("gate rojo: test_x"));
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "merge");
    assert!(e.recibos["r1"].get(MARCA_RECHAZO_GITHUB).is_some());
    assert_eq!(e.estados.len(), 1, "constancia de estado, no buzón");
    let (m, _) = correr(mundo(), uno("r1", Value::Null), ent, AHORA + 700.0, e);
    assert!(
        m.comments.is_empty(),
        "el mismo rojo no se comenta dos veces"
    );
}

// ------------------------------------------------------------------ resume

fn lanzado(extra: Value) -> Value {
    let mut d = json!({"id": "r1", "project": "/repo", "status": "lanzado", "session": 1, "created": AHORA - 4000.0});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    d
}

#[test]
fn detenido_con_dependencia_abierta_espera_el_ticket_sin_avisar() {
    let (_, e) = correr(
        mundo(),
        uno("r1", lanzado(json!({}))),
        vec![("r1".into(), entrada("r1", json!({"de": ["T-0"]})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "ticket");
    assert_eq!(e.recibos["r1"]["espera"]["de"], "T-0");
    assert!(e.avisos.is_empty());
}

#[test]
fn detenido_sin_causa_avisa_al_pm_con_sus_dos_salidas() {
    let (_, e) = correr(
        mundo(),
        uno("r1", lanzado(json!({}))),
        vec![("r1".into(), entrada("r1", json!({"de": []})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "sin-causa");
    assert_eq!(e.avisos.len(), 1);
    assert!(e.avisos[0]
        .2
        .contains("relay inbox lanzar /g/inbox --ticket T-1 --retry"));
    assert!(e.avisos[0]
        .2
        .contains("relay dev_worktree descartar /g/inbox --pedido r1"));
}

#[test]
fn dependencia_cerrada_retoma_una_vez() {
    let d = lanzado(
        json!({"espera": {"regla": "resume", "tipo": "ticket", "de": "T-0", "commit": null}}),
    );
    let (_, e) = correr(
        mundo(),
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({"de": []})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(e.recibos["r1"]["resume_enviado"], "T-0");
    assert!(e.recibos["r1"].get("espera").is_none());
    assert_eq!(e.avisos.len(), 1);
    assert!(e.avisos[0].2.contains("r1 esperaba T-0 (cerrado)"));
    let (_, e) = correr(
        mundo(),
        uno("r1", Value::Null),
        vec![("r1".into(), entrada("r1", json!({"de": []})))],
        AHORA,
        e,
    );
    assert_eq!(e.avisos.len(), 1);
}

#[test]
fn dev_vivo_o_reciente_no_se_declara_detenido() {
    let (_, e) = correr(
        FakeWorld {
            alive: true,
            ..mundo()
        },
        uno("r1", lanzado(json!({}))),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(e.recibos["r1"].get("espera").is_none());
    let (_, e) = correr(
        mundo(),
        uno("r1", lanzado(json!({"created": AHORA - 60.0}))),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(e.recibos["r1"].get("espera").is_none());
}

// ------------------------------------------------------------------ follow-up

#[test]
fn al_tope_la_causa_resuelta_borra_la_excepcion_sin_recordar() {
    let d = recibo(
        "r1",
        json!({"excepcion": {"regla": "registrar", "motivo": "viejo", "commit": "c1"},
        "avisado_ts": AHORA - TOPE - 1.0}),
    );
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        ..mundo()
    };
    let (m, e) = correr(
        m,
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(m.calls.len(), 2, "reintenta la regla al tope");
    assert!(e.recibos["r1"].get("excepcion").is_none());
    assert!(e.recibos["r1"].get("avisado_ts").is_none());
    assert!(e.avisos.is_empty());
}

#[test]
fn recordatorio_lleva_el_motivo_de_ahora() {
    let d = recibo(
        "r1",
        json!({"excepcion": {"regla": "registrar", "motivo": "viejo", "commit": "c1"},
        "avisado_ts": AHORA - TOPE - 1.0}),
    );
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        responses: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Error("nuevo.".into())),
        )],
        ..mundo()
    };
    let (_, e) = correr(
        m,
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(e.avisos.len(), 1);
    assert!(e.avisos[0].2.contains("nuevo."));
    assert!(!e.avisos[0].2.contains("viejo"));
}

#[test]
fn reubicada_con_head_nuevo_se_re_registra_y_reubicando_no() {
    let ent = vec![("r1".into(), entrada("r1", json!({})))];
    let m = FakeWorld {
        head: Some("h2".into()),
        secured: Some((5, "h3".into())),
        ..mundo()
    };
    let d = recibo(
        "r1",
        json!({"pr": 5, "pr_head": "h2", "commit": "h3", "reubicada": true}),
    );
    let (m, _) = correr(m, uno("r1", d), ent.clone(), AHORA, Efe::default());
    assert_eq!(
        m.calls.last().unwrap(),
        "dev_worktree registrar-pr /g/inbox --pedido r1 --pr 5 --sha h3"
    );
    let d = recibo(
        "r1",
        json!({"pr": 5, "pr_head": "h2", "commit": "h3", "reubicada": true, "reubicando": true}),
    );
    let (m, _) = correr(mundo(), uno("r1", d), ent.clone(), AHORA, Efe::default());
    assert!(m.calls.is_empty());
    let d = recibo("r1", json!({"pr": 5, "pr_head": "c1", "reubicada": true}));
    let (m, _) = correr(mundo(), uno("r1", d), ent, AHORA, Efe::default());
    assert!(m.calls.is_empty(), "commit igual al head no aplica");
}

#[test]
fn correccion_no_contenida_en_pr_abierta_sube_y_registra_el_commit_entregado() {
    let ent = vec![("r1".into(), entrada("r1", json!({})))];
    // A green gate row over the old head is still fresh: the PR does not
    // count as quiet yet, and the correction must not wait for that.
    let m = FakeWorld {
        secured: Some((5, "h3".into())),
        contained: Some(Ok(false)),
        gates: Some(vec![
            json!({"sha": "h2", "resultado": "ok", "fin_ts": AHORA - 5.0}),
        ]),
        ..mundo()
    };
    let d = recibo("r1", json!({"pr": 5, "pr_head": "h2", "commit": "h3"}));
    let (m, e) = correr(m, uno("r1", d), ent.clone(), AHORA, Efe::default());
    assert_eq!(
        m.calls,
        vec![
            "asegurar r1",
            "dev_worktree registrar-pr /g/inbox --pedido r1 --pr 5 --sha h3"
        ]
    );
    // Once registered, the head is the delivered commit: a second pass
    // pushes and registers nothing.
    let d = recibo("r1", json!({"pr": 5, "pr_head": "h3", "commit": "h3"}));
    let (m, _) = correr(
        FakeWorld {
            secured: Some((5, "h3".into())),
            ..mundo()
        },
        uno("r1", d),
        ent,
        AHORA + 10.0,
        e,
    );
    assert!(m.calls.is_empty());
}

#[test]
fn commit_ya_contenido_en_pr_head_no_sube_ni_registra() {
    let m = FakeWorld {
        secured: Some((5, "h1".into())),
        contained: Some(Ok(true)),
        gates: Some(vec![
            json!({"sha": "h2", "resultado": "ok", "fin_ts": AHORA - 5.0}),
        ]),
        ..mundo()
    };
    let d = recibo("r1", json!({"pr": 5, "pr_head": "h2", "commit": "h1"}));
    let (m, _) = correr(
        m,
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(
        m.calls.is_empty(),
        "main sincronizada encima no se rebobina"
    );
}

#[test]
fn error_al_leer_la_ascendencia_no_sube_nada() {
    let m = FakeWorld {
        secured: Some((5, "h3".into())),
        contained: Some(Err(Falla::Error(
            "no se pudo comprobar la ascendencia".into(),
        ))),
        ..mundo()
    };
    let d = recibo("r1", json!({"pr": 5, "pr_head": "h2", "commit": "h3"}));
    let (m, e) = correr(
        m,
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(m.calls.is_empty());
    assert_eq!(e.recibos["r1"]["excepcion"]["regla"], "registrar");
}

#[test]
fn pr_quieta_con_excepcion_del_pm_o_espera_vigente_no_se_toca() {
    let ent = vec![("r1".into(), entrada("r1", json!({})))];
    for extra in [
        json!({"excepcion": {"regla": "registrar", "motivo": "x", "commit": "h1"}, "avisado_ts": AHORA}),
        json!({"espera": {"regla": "registrar", "tipo": "merge", "de": 3, "commit": "h1", "proximo": AHORA + 100.0}}),
    ] {
        let mut d = recibo("r1", json!({"pr": 5, "pr_head": "h2", "commit": "h1"}));
        for (k, v) in extra.as_object().unwrap() {
            d[k] = v.clone();
        }
        let (m, _) = correr(
            FakeWorld {
                head: Some("h2".into()),
                ..mundo()
            },
            uno("r1", d),
            ent.clone(),
            AHORA,
            Efe::default(),
        );
        assert!(m.calls.is_empty());
    }
}

#[test]
fn cuota_agotada_de_la_forja_es_espera_transitoria_sin_encargo() {
    use relay_engine_motor::motor_real::falla_forja;
    assert!(
        matches!(falla_forja("API rate limit exceeded for user".into()), Falla::Espera { ref tipo, .. } if tipo == "transitorio")
    );
    assert!(matches!(
        falla_forja("HTTP 404: Not Found".into()),
        Falla::Error(_)
    ));
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        responses: vec![(
            "dev_worktree registrar-pr".into(),
            Err(falla_forja("secondary rate limit".into())),
        )],
        ..mundo()
    };
    let (_, e) = correr(
        m,
        uno("r1", recibo("r1", json!({}))),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "transitorio");
    assert!(e.avisos.is_empty());
}

#[test]
fn cierre_del_superseded_solo_si_abierta_distinta_y_del_ticket_y_su_fallo_no_impide_el_registro() {
    let superseded = |pid: &str, ticket: Value, pr: u64| {
        (
            pid.to_string(),
            recibo(
                pid,
                json!({"status": "superseded", "superseded_by": "r1", "ticket": ticket, "pr": pr}),
            ),
        )
    };
    let ent = || {
        vec![
            ("r1".into(), entrada("r1", json!({}))),
            ("r0".into(), entrada("r0", json!({}))),
        ]
    };
    // Same PR as the new one: nothing to close.
    let m = FakeWorld {
        secured: Some((40, "f00d".into())),
        open: Some(true),
        ..mundo()
    };
    let (m, _) = correr(
        m,
        vec![
            superseded("r0", json!("T-1"), 40),
            ("r1".into(), recibo("r1", json!({}))),
        ],
        ent(),
        AHORA,
        Efe::default(),
    );
    assert!(m.closed.is_empty());
    // Already closed on the forge: not closed again.
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        open: Some(false),
        ..mundo()
    };
    let (m, _) = correr(
        m,
        vec![
            superseded("r0", json!("T-1"), 40),
            ("r1".into(), recibo("r1", json!({}))),
        ],
        ent(),
        AHORA,
        Efe::default(),
    );
    assert!(m.closed.is_empty());
    // Receipt without ticket resolves it from the launch log; another ticket is left alone.
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        open: Some(true),
        ..mundo()
    };
    let recibos = vec![
        superseded("r0", Value::Null, 40),
        superseded("r9", json!("OTRO"), 41),
        ("r1".into(), recibo("r1", json!({}))),
    ];
    let (m, _) = correr(m, recibos, ent(), AHORA, Efe::default());
    assert_eq!(m.closed, vec![40]);
    // A failed close is noted and the registration still happens.
    let m = FakeWorld {
        secured: Some((42, "f00d".into())),
        open: Some(true),
        close_fails: true,
        ..mundo()
    };
    let (m, e) = correr(
        m,
        vec![
            superseded("r0", json!("T-1"), 40),
            ("r1".into(), recibo("r1", json!({}))),
        ],
        ent(),
        AHORA,
        Efe::default(),
    );
    assert!(m
        .calls
        .iter()
        .any(|l| l.starts_with("dev_worktree registrar-pr")));
    assert!(e.recibos["r1"]["cierre_pr_fallido"][0]
        .as_str()
        .unwrap()
        .contains("red caída"));
}

/// Time queued behind a resource guard is not a stopped dev: the clock starts
/// at the launch record (`entry.ts`), not at the receipt's `created`
/// (2026-12-08: queued 37 min on low disk, flagged 4 min after launch).
#[test]
fn queued_time_does_not_count_toward_stopped() {
    let (_, e) = correr(
        mundo(),
        uno("r1", lanzado(json!({}))),
        vec![("r1".into(), entrada("r1", json!({"ts": AHORA - 240.0})))],
        AHORA,
        Efe::default(),
    );
    assert!(e.recibos["r1"].get("espera").is_none());
    assert!(e.avisos.is_empty());
}

// ------------------------------------------------------- dev turn end

fn harness_dev(extra: Value) -> Value {
    let mut d = lanzado(json!({"session": "ses_dev1"}));
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    d
}

/// COMPROMISO C3: this rule no longer resumes a harness dev whose turn
/// ended without delivering, and never marks it terminal: it declares
/// the plain `sin-causa` wait and tells the PM once. Handing an idle
/// dev's ticket to the supervisor (after `n_dev` terms) is the dev rung
/// of the commitments ladder, covered by `compromiso_dev`.
#[test]
fn a_harness_dev_whose_turn_ended_gets_the_sin_causa_wait() {
    let (_m, e) = correr(
        mundo(),
        uno("r1", harness_dev(json!({}))),
        vec![("r1".into(), entrada("r1", json!({"de": []})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(
        e.recibos["r1"]["status"], "lanzado",
        "this rule never ends a request: {}",
        e.recibos["r1"]
    );
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "sin-causa");
    assert_eq!(e.avisos.len(), 1);
    assert_eq!(e.avisos[0].0, "PM-x");
    assert!(
        e.avisos[0].2.contains("pedido detenido sin commit"),
        "{}",
        e.avisos[0].2
    );
}

/// Real shapes (2026-12-10): the session lives only in the launch record and
/// its `ts` is a local RFC 3339 stamp; the receipt has none. Before, the
/// unparsable first stamp stopped the clock and no dev was ever declared
/// stopped.
#[test]
fn a_dev_launched_with_a_local_stamp_is_declared_stopped() {
    let d = lanzado(json!({"session": null, "created": "1970-01-12 10:00 -0300"}));
    let (_m, e) = correr(
        mundo(),
        uno("r1", d),
        vec![(
            "r1".into(),
            entrada(
                "r1",
                json!({"de": [], "session": "ses_dev1", "ts": "1970-01-12T10:00:00-03:00"}),
            ),
        )],
        AHORA,
        Efe::default(),
    );
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "sin-causa");
    assert_eq!(e.recibos["r1"]["status"], "lanzado");
}

/// 2026-12-21: a delivered rework was refused because its rival order held
/// the ticket's open PR #2230; the refusal became a PM exception, and after
/// the rival was discarded nothing retried for 35 min. The refusal is now a
/// wait on that PR: skipped while a delivered receipt holds it, registered
/// on the first pass after it goes.
#[test]
fn registro_rechazado_por_pr_ajena_viva_reintenta_al_irse_el_rival() {
    let espera = json!({"espera": {"regla": "registrar", "tipo": "pr-ajena", "de": 3,
                                   "commit": "c1", "proximo": AHORA + 100.0}});
    let ent = vec![
        ("r1".into(), entrada("r1", json!({}))),
        ("r0".into(), entrada("r0", json!({}))),
    ];
    let vivo = FakeWorld {
        secured: Some((42, "f00d".into())),
        ..mundo()
    };
    let recibos = vec![
        ("r1".to_string(), recibo("r1", espera.clone())),
        (
            "r0".to_string(),
            recibo("r0", json!({"pr": 3, "pr_head": "c0", "commit": "c0"})),
        ),
    ];
    let (m, _) = correr(vivo, recibos, ent.clone(), AHORA, Efe::default());
    assert!(
        !m.calls.iter().any(|c| c.contains("r1")),
        "the rival still holds #3: {:?}",
        m.calls
    );
    let solo = FakeWorld {
        secured: Some((42, "f00d".into())),
        ..mundo()
    };
    let (m, _) = correr(
        solo,
        uno("r1", recibo("r1", espera)),
        ent,
        AHORA,
        Efe::default(),
    );
    assert_eq!(
        m.calls,
        vec![
            "asegurar r1",
            "dev_worktree registrar-pr /g/inbox --pedido r1 --pr 42 --sha f00d",
        ]
    );
}
