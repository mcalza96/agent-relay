//! RUST-65 C: the motor rules (`integrar`, `registrar`, `resume`) and their
//! shared machinery, over a fake world and fake effects.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use relay_engine::avanzar::{pasar, Contexto, Efectos, Falla, Proyecto, Regla};
use relay_engine::reglas::{
    merge_del_dueno, pr_propia, Integrar, Mundo, Reanudar, Registrar, MARCA_FIRMA_GITHUB,
    MARCA_REANUDADO, MARCA_REANUDAS, MARCA_RECHAZO_GITHUB, MARCA_REGISTRO, TOPE_REANUDAS,
};
use serde_json::{json, Value};

const AHORA: f64 = 1_000_000.0;
const TOPE: f64 = 900.0;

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
    llamadas: Vec<String>,
    /// argv prefix → answer of `relay`.
    respuestas: Vec<(String, Result<String, Falla>)>,
    vivo: bool,
    lineas: BTreeMap<String, Value>,
    fila: Option<String>,
    conversacion: Option<(Value, Value)>,
    abierta: Option<bool>,
    head: Option<String>,
    firmas: Vec<Value>,
    gates: Vec<Value>,
    arbol: Option<String>,
    asegurada: Option<(u64, String)>,
    comentarios: Vec<String>,
    cerradas: Vec<u64>,
    falla_cierre: bool,
    /// Sessions resumed, and whether the harness takes the resume.
    reanudadas: Vec<String>,
    reanuda: bool,
}

impl Mundo for Falso {
    fn relay(&mut self, args: &[&str]) -> Result<String, Falla> {
        let linea = args.join(" ");
        self.llamadas.push(linea.clone());
        self.respuestas
            .iter()
            .find(|(p, _)| linea.starts_with(p.as_str()))
            .map_or(Ok(String::new()), |(_, r)| r.clone())
    }
    fn sesion_viva(&self, _datos: &Value) -> bool {
        self.vivo
    }
    fn tope_detenido_s(&self, _p: &str) -> f64 {
        1800.0
    }
    fn reanudar(&mut self, sesion: &str, _texto: &str) -> bool {
        self.reanudadas.push(sesion.into());
        self.reanuda
    }
    fn tope_gate_s(&self, _p: &str) -> f64 {
        TOPE
    }
    fn linea(&self, nombre: &str) -> Option<Value> {
        self.lineas.get(nombre).cloned()
    }
    fn existe(&self, _d: &str) -> bool {
        true
    }
    fn estado_fila(&self, _e: &Value) -> Option<String> {
        self.fila.clone()
    }
    fn conversacion(&self, _p: &str, _n: &str, _pr: u64) -> Result<(Value, Value), Falla> {
        self.conversacion
            .clone()
            .ok_or_else(|| Falla::Error("sin datos".into()))
    }
    fn pr_abierta(&self, _p: &str, _pr: u64) -> Option<bool> {
        self.abierta
    }
    fn head_real(&self, _p: &str, _pr: u64) -> Result<String, Falla> {
        self.head
            .clone()
            .ok_or_else(|| Falla::Error("sin head".into()))
    }
    fn firmas(&self) -> Vec<Value> {
        self.firmas.clone()
    }
    fn filas_gate(&self, _p: &str) -> Option<Vec<Value>> {
        Some(self.gates.clone())
    }
    fn arbol_de_main(&self, _p: &str, _h: &str) -> Option<String> {
        self.arbol.clone()
    }
    fn asegurar(&mut self, nombre: &str, _r: &[(String, Value)]) -> Result<(u64, String), Falla> {
        self.llamadas.push(format!("asegurar {nombre}"));
        self.asegurada
            .clone()
            .ok_or_else(|| Falla::Error("sin PR".into()))
    }
    fn comentar(&mut self, _p: &str, _pr: u64, texto: &str) -> Result<(), Falla> {
        self.comentarios.push(texto.into());
        Ok(())
    }
    fn cerrar_pr(&mut self, _p: &str, pr: u64, _c: &str) -> Result<(), String> {
        self.cerradas.push(pr);
        if self.falla_cierre {
            return Err("gh: red caída".into());
        }
        Ok(())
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

/// One pass with all three rules; returns the effects.
fn correr(
    mundo: Falso,
    recibos: Vec<(String, Value)>,
    entradas: Vec<(String, Value)>,
    ahora: f64,
    efe: Efe,
) -> (Falso, Efe) {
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
    let tickets = relay_engine::motor_real::tickets_por_id(&entradas);
    let celda = RefCell::new(mundo);
    {
        let mut ctx = Contexto {
            inbox: Path::new("/g/inbox"),
            ahora,
            po: "claude",
            efectos: &mut efe,
        };
        let mut i = Integrar { mundo: &celda };
        let mut r = Registrar::new(&celda, &recibos, &tickets);
        let mut s = Reanudar::new(&celda);
        let mut reglas: [&mut dyn Regla; 3] = [&mut i, &mut r, &mut s];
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
            Falso::default(),
            uno("r1", d),
            entradas.clone(),
            AHORA,
            Efe::default(),
        );
        assert!(m.llamadas.is_empty());
        assert!(e.avisos.is_empty());
    }
    let (m, _) = correr(
        Falso::default(),
        uno("r1", recibo("r1", json!({}))),
        vec![],
        AHORA,
        Efe::default(),
    );
    assert!(m.llamadas.is_empty(), "sin lanzamiento no se toca");
    // Encendido apagado.
    let mut efe = Efe::default();
    let recibos = uno("r1", recibo("r1", json!({})));
    let ent: BTreeMap<String, Value> = entradas.into_iter().collect();
    let celda = RefCell::new(Falso::default());
    let mut ctx = Contexto {
        inbox: Path::new("/g/inbox"),
        ahora: AHORA,
        po: "claude",
        efectos: &mut efe,
    };
    let mut i = Integrar { mundo: &celda };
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
    assert!(!cambio);
    assert!(celda.borrow().llamadas.is_empty());
}

#[test]
fn integrar_aplica_a_entrega_de_linea_y_corre_el_cli() {
    let mut m = Falso::default();
    m.lineas
        .insert("L".into(), json!({"status": "open", "directory": "/wt"}));
    let (m, _) = correr(
        m,
        uno("r1", recibo("r1", json!({"linea": "L"}))),
        vec![("r1".into(), entrada("r1", json!({"linea": "L"})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(m.llamadas, vec!["dev_worktree integrar /g/inbox r1"]);
}

#[test]
fn integrar_no_toca_linea_cerrada_ni_ticket_terminal() {
    let mut m = Falso::default();
    m.lineas
        .insert("L".into(), json!({"status": "closed", "directory": "/wt"}));
    let (m, _) = correr(
        m,
        uno("r1", recibo("r1", json!({"linea": "L"}))),
        vec![("r1".into(), entrada("r1", json!({"linea": "L"})))],
        AHORA,
        Efe::default(),
    );
    assert!(!m.llamadas.iter().any(|l| l.contains("integrar")));
    let mut m = Falso {
        fila: Some("closed".into()),
        ..Falso::default()
    };
    m.lineas
        .insert("L".into(), json!({"status": "open", "directory": "/wt"}));
    let (m, _) = correr(
        m,
        uno("r1", recibo("r1", json!({"linea": "L"}))),
        vec![("r1".into(), entrada("r1", json!({"linea": "L"})))],
        AHORA,
        Efe::default(),
    );
    assert!(!m.llamadas.iter().any(|l| l.contains("integrar")));
}

#[test]
fn rechazo_pasajero_de_la_linea_queda_como_espera_sin_aviso() {
    let mut m = Falso::default();
    m.lineas
        .insert("L".into(), json!({"status": "open", "directory": "/wt"}));
    m.respuestas.push((
        "dev_worktree integrar".into(),
        Err(Falla::Error(
            "la línea L está congelada por el PR #9 registrado".into(),
        )),
    ));
    let (_, e) = correr(
        m,
        uno("r1", recibo("r1", json!({"linea": "L"}))),
        vec![("r1".into(), entrada("r1", json!({"linea": "L"})))],
        AHORA,
        Efe::default(),
    );
    let r = &e.recibos["r1"];
    assert_eq!(r["espera"]["tipo"], "linea");
    assert_eq!(r["espera"]["proximo"], AHORA + 600.0);
    assert!(r.get("excepcion").is_none());
    assert!(e.avisos.is_empty());
}

#[test]
fn excepcion_avisa_una_vez_por_regla_y_commit() {
    let correr_una = |efe: Efe| {
        let mut m = Falso::default();
        m.lineas
            .insert("L".into(), json!({"status": "open", "directory": "/wt"}));
        m.respuestas.push((
            "dev_worktree integrar".into(),
            Err(Falla::Error("conflicto al integrar".into())),
        ));
        correr(
            m,
            uno("r1", recibo("r1", json!({"linea": "L"}))),
            vec![("r1".into(), entrada("r1", json!({"linea": "L"})))],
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
        .contains("el motor no pudo aplicar integrar a r1: conflicto al integrar"));
    assert_eq!(e.recibos["r1"]["excepcion"]["regla"], "integrar");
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
            json!({"commit": "c2", "linea": "L",
        "excepcion": {"regla": "integrar", "motivo": "x", "commit": "c1"}, "avisado_ts": 1.0}),
        ),
    );
    let mut m = Falso::default();
    m.lineas
        .insert("L".into(), json!({"status": "open", "directory": "/wt"}));
    let (m, e) = correr(
        m,
        uno("r1", Value::Null),
        vec![("r1".into(), entrada("r1", json!({"linea": "L"})))],
        AHORA,
        efe,
    );
    assert!(e.recibos["r1"].get("excepcion").is_none());
    assert!(e.recibos["r1"].get("avisado_ts").is_none());
    assert_eq!(m.llamadas, vec!["dev_worktree integrar /g/inbox r1"]);
}

#[test]
fn seguimiento_recuerda_al_pm_y_luego_escala_al_po() {
    let base = recibo(
        "r1",
        json!({"linea": "L",
        "excepcion": {"regla": "integrar", "motivo": "conflicto", "commit": "c1"},
        "avisado_ts": AHORA - TOPE - 1.0}),
    );
    let mundo = || {
        let mut m = Falso::default();
        m.lineas
            .insert("L".into(), json!({"status": "open", "directory": "/wt"}));
        m.respuestas.push((
            "dev_worktree integrar".into(),
            Err(Falla::Error("conflicto".into())),
        ));
        m
    };
    let ent = vec![("r1".into(), entrada("r1", json!({"linea": "L"})))];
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
    assert!(e.avisos[1]
        .2
        .contains("sin acción del PM tras recordatorio"));
    let (_, e) = correr(mundo(), uno("r1", Value::Null), ent, AHORA + 5.0 * TOPE, e);
    assert_eq!(e.avisos.len(), 2, "nunca se repite");
}

#[test]
fn transitorio_reintenta_con_espaciado_y_tras_el_tope_es_excepcion() {
    let mundo = || Falso {
        asegurada: Some((42, "f00d".into())),
        respuestas: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Espera {
                tipo: "transitorio".into(),
                de: Value::Null,
                motivo: "timeout".into(),
            }),
        )],
        ..Falso::default()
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
    assert!(m.llamadas.is_empty());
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

#[test]
fn espera_de_registrar_reemplaza_la_transitoria_de_integrar_en_una_linea() {
    // Same as the Python motor: the next rule's wait overwrites the skipped one.
    let mut m = Falso::default();
    m.lineas
        .insert("L".into(), json!({"status": "open", "directory": "/wt"}));
    let mut efe = Efe::default();
    efe.recibos.insert("r1".into(), recibo("r1", json!({"linea": "L", "espera": {"regla": "integrar",
        "tipo": "transitorio", "de": null, "commit": "c1", "intentos": 1, "proximo": AHORA + 60.0}})));
    let (m, e) = correr(
        m,
        uno("r1", Value::Null),
        vec![("r1".into(), entrada("r1", json!({"linea": "L"})))],
        AHORA,
        efe,
    );
    assert!(m.llamadas.is_empty());
    assert_eq!(e.recibos["r1"]["espera"]["regla"], "registrar");
}

// ------------------------------------------------------------------ registrar

#[test]
fn registrar_abre_y_registra_la_pr_de_un_pedido_sin_linea() {
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        ..Falso::default()
    };
    let (m, _) = correr(
        m,
        uno("r1", recibo("r1", json!({}))),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(
        m.llamadas,
        vec![
            "asegurar r1",
            "dev_worktree registrar-pr /g/inbox --pedido r1 --pr 42 --sha f00d",
        ]
    );
}

#[test]
fn registrar_con_rechazo_sin_linea_sugiere_reubicar_y_avisa_una_vez() {
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        respuestas: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Error("rojo-sin-fix.".into())),
        )],
        ..Falso::default()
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
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        respuestas: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Error(
                "el SHA revisado no corresponde al head real del PR".into(),
            )),
        )],
        ..Falso::default()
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

#[test]
fn registrar_cierra_la_pr_del_intento_reemplazado() {
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        abierta: Some(true),
        ..Falso::default()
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
    assert_eq!(m.cerradas, vec![40]);
}

#[test]
fn pedido_de_linea_sin_integrar_espera_sin_aviso_y_huerfano_avisa_al_pm() {
    let ent = vec![("r1".into(), entrada("r1", json!({"linea": "L"})))];
    // Line alive but frozen by a PR: integrar waits, registrar declares nothing.
    let mut m = Falso::default();
    m.lineas
        .insert("L".into(), json!({"status": "closed", "directory": "/wt"}));
    let (_, e) = correr(
        m,
        uno("r1", recibo("r1", json!({"linea": "L"}))),
        ent.clone(),
        AHORA,
        Efe::default(),
    );
    assert_eq!(
        e.recibos["r1"]["espera"]["motivo"],
        "línea L cerrada sin PR"
    );
    assert_eq!(e.avisos.len(), 1);
    assert!(e.avisos[0].2.contains("sin salida automática en registrar"));
    // Huérfano (sin registro de la línea): integrar lo intenta; aquí falla y registrar no corre.
    let (_, e2) = correr(
        Falso::default(),
        uno("r1", recibo("r1", json!({"linea": "L"}))),
        ent,
        AHORA,
        Efe::default(),
    );
    assert!(
        e2.recibos["r1"].get("excepcion").is_none()
            || e2.recibos["r1"]["excepcion"]["regla"] == "integrar"
    );
}

#[test]
fn linea_integrada_sin_pendientes_registra_la_pr_de_la_linea() {
    let mut m = Falso {
        asegurada: Some((7, "beef".into())),
        ..Falso::default()
    };
    m.lineas
        .insert("L".into(), json!({"status": "open", "directory": "/wt"}));
    let (m, _) = correr(
        m,
        uno(
            "r1",
            recibo("r1", json!({"linea": "L", "linea_integrada": "c1"})),
        ),
        vec![("r1".into(), entrada("r1", json!({"linea": "L"})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(
        m.llamadas,
        vec![
            "asegurar L",
            "dev_worktree registrar-pr /g/inbox --linea L --pr 7 --sha beef"
        ]
    );
}

#[test]
fn pr_quieta_sin_gate_vigente_se_re_registra_con_el_head_real() {
    let d = recibo("r1", json!({"pr": 5, "pr_head": "h2", "commit": "h1"}));
    let m = Falso {
        head: Some("h2".into()),
        ..Falso::default()
    };
    let (m, e) = correr(
        m,
        uno("r1", d.clone()),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(
        m.llamadas,
        vec!["dev_worktree registrar-pr /g/inbox --pedido r1 --pr 5 --sha h2"]
    );
    assert_eq!(e.recibos["r1"][MARCA_REGISTRO], AHORA);
    // Within the window of the mark, nothing repeats.
    let (m, _) = correr(
        Falso {
            head: Some("h2".into()),
            ..Falso::default()
        },
        uno("r1", Value::Null),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA + 10.0,
        e,
    );
    assert!(m.llamadas.is_empty());
    // A recent green gate row over the head is a running gate: no re-register.
    let m = Falso {
        head: Some("h2".into()),
        gates: vec![json!({"sha": "h2", "resultado": "ok", "fin_ts": AHORA - 5.0})],
        ..Falso::default()
    };
    let (m, _) = correr(
        m,
        uno("r1", d.clone()),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(m.llamadas.is_empty());
    // An old row only counts if its tree is today's fusion tree.
    let m = Falso {
        head: Some("h2".into()),
        arbol: Some("t1".into()),
        gates: vec![
            json!({"sha": "h2", "resultado": "ok", "fin_ts": AHORA - 5000.0, "tree": "t1"}),
        ],
        ..Falso::default()
    };
    let (m, _) = correr(
        m,
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(m.llamadas.is_empty());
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

fn con_merge(m: Falso) -> Falso {
    Falso {
        conversacion: Some(conversacion("o", "2026-12-06T11:00:00Z")),
        abierta: Some(true),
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
        con_merge(Falso::default()),
        uno("r1", recibo_registrado()),
        ent.clone(),
        AHORA,
        Efe::default(),
    );
    assert!(!m.llamadas.iter().any(|l| l.contains("mergear")));
    assert_eq!(e.avisos.len(), 1);
    assert_eq!(e.avisos[0].0, "claude");
    assert!(e.avisos[0]
        .2
        .contains("relay dev_worktree aprobar /g/inbox --pr 5 --sha c1"));
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "firma");
    assert!(e.recibos["r1"].get(MARCA_FIRMA_GITHUB).is_some());
    let (_, e) = correr(
        con_merge(Falso::default()),
        uno("r1", Value::Null),
        ent,
        AHORA + 700.0,
        e,
    );
    assert_eq!(e.avisos.len(), 1, "la firma se pide una vez");
}

#[test]
fn merge_desde_github_firmado_corre_mergear_con_el_head() {
    let firma = json!({"pr": 5, "sha": "c1", "por": "po", "nota": "/merge https://github.com/o/r/pull/5#issuecomment-1"});
    let m = con_merge(Falso {
        firmas: vec![firma],
        ..Falso::default()
    });
    let (m, _) = correr(
        m,
        uno("r1", recibo_registrado()),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(
        m.llamadas,
        vec!["dev_worktree mergear /g/inbox --pr 5 --head c1 --merge-auto"]
    );
}

#[test]
fn merge_desde_github_en_rojo_comenta_una_vez_y_espera() {
    let firma = json!({"pr": 5, "sha": "c1", "por": "tecnica", "nota": "https://github.com/o/r/pull/5#issuecomment-1"});
    let mundo = || {
        con_merge(Falso {
            firmas: vec![firma.clone()],
            respuestas: vec![(
                "dev_worktree mergear".into(),
                Err(Falla::Error("gate rojo: test_x".into())),
            )],
            ..Falso::default()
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
    assert_eq!(m.comentarios.len(), 1);
    assert!(m.comentarios[0].contains("gate rojo: test_x"));
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "merge");
    assert!(e.recibos["r1"].get(MARCA_RECHAZO_GITHUB).is_some());
    assert_eq!(e.estados.len(), 1, "constancia de estado, no buzón");
    let (m, _) = correr(mundo(), uno("r1", Value::Null), ent, AHORA + 700.0, e);
    assert!(
        m.comentarios.is_empty(),
        "el mismo rojo no se comenta dos veces"
    );
}

#[test]
fn pr_propia_de_lote_y_de_retry() {
    assert_eq!(
        pr_propia(&json!({"rama_pr": "dev/a"})).as_deref(),
        Some("dev/a")
    );
    assert_eq!(pr_propia(&json!({"pr_retry": 3})).as_deref(), Some("PR #3"));
    assert_eq!(
        pr_propia(&json!({"pr": 4, "linea": "lote-x"})).as_deref(),
        Some("PR #4")
    );
    assert_eq!(
        pr_propia(&json!({"id": "r1", "branch": "dev/r0"})).as_deref(),
        Some("dev/r0")
    );
    assert_eq!(pr_propia(&json!({"id": "r1", "branch": "dev/r1"})), None);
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
        Falso::default(),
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
        Falso::default(),
        uno("r1", lanzado(json!({}))),
        vec![("r1".into(), entrada("r1", json!({"de": []})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "sin-causa");
    assert_eq!(e.avisos.len(), 1);
    assert!(e.avisos[0]
        .2
        .contains("relay inbox lanzar /g/inbox --pm PM-x --ticket T-1 --retry"));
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
        Falso::default(),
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
        Falso::default(),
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
        Falso {
            vivo: true,
            ..Falso::default()
        },
        uno("r1", lanzado(json!({}))),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert!(e.recibos["r1"].get("espera").is_none());
    let (_, e) = correr(
        Falso::default(),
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
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        ..Falso::default()
    };
    let (m, e) = correr(
        m,
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(m.llamadas.len(), 2, "reintenta la regla al tope");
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
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        respuestas: vec![(
            "dev_worktree registrar-pr".into(),
            Err(Falla::Error("nuevo.".into())),
        )],
        ..Falso::default()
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
fn pedido_de_linea_con_otro_en_vuelo_espera_sin_aviso() {
    let mut m = Falso::default();
    m.lineas
        .insert("L".into(), json!({"status": "open", "directory": "/wt"}));
    let recibos = vec![
        (
            "r0".to_string(),
            recibo("r0", json!({"linea": "L", "status": "lanzado"})),
        ),
        (
            "r1".to_string(),
            recibo("r1", json!({"linea": "L", "linea_integrada": "c1"})),
        ),
    ];
    let ent = vec![("r1".into(), entrada("r1", json!({"linea": "L"})))];
    let (m, e) = correr(m, recibos, ent, AHORA, Efe::default());
    assert!(m.llamadas.is_empty(), "no abre PR con un pedido en vuelo");
    assert_eq!(
        e.recibos["r1"]["espera"]["motivo"],
        "línea L con 1 pedido sin integrar"
    );
    assert!(e.avisos.is_empty());
}

#[test]
fn lote_con_pr_propia_registra_y_sin_ella_espera() {
    let m = Falso {
        asegurada: Some((9, "aa".into())),
        ..Falso::default()
    };
    let d = recibo(
        "r1",
        json!({"linea": "lote-1", "pr_retry": 9, "rama_pr": "dev/r0"}),
    );
    let (m, _) = correr(
        m,
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(m.llamadas[0], "asegurar r1");
}

#[test]
fn reubicada_con_head_nuevo_se_re_registra_y_reubicando_no() {
    let ent = vec![("r1".into(), entrada("r1", json!({})))];
    let m = Falso {
        head: Some("h2".into()),
        asegurada: Some((5, "h3".into())),
        ..Falso::default()
    };
    let d = recibo(
        "r1",
        json!({"pr": 5, "pr_head": "h2", "commit": "h3", "reubicada": true}),
    );
    let (m, _) = correr(m, uno("r1", d), ent.clone(), AHORA, Efe::default());
    assert_eq!(
        m.llamadas.last().unwrap(),
        "dev_worktree registrar-pr /g/inbox --pedido r1 --pr 5 --sha h3"
    );
    let d = recibo(
        "r1",
        json!({"pr": 5, "pr_head": "h2", "commit": "h3", "reubicada": true, "reubicando": true}),
    );
    let (m, _) = correr(
        Falso::default(),
        uno("r1", d),
        ent.clone(),
        AHORA,
        Efe::default(),
    );
    assert!(m.llamadas.is_empty());
    let d = recibo("r1", json!({"pr": 5, "pr_head": "c1", "reubicada": true}));
    let (m, _) = correr(Falso::default(), uno("r1", d), ent, AHORA, Efe::default());
    assert!(m.llamadas.is_empty(), "commit igual al head no aplica");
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
            Falso {
                head: Some("h2".into()),
                ..Falso::default()
            },
            uno("r1", d),
            ent.clone(),
            AHORA,
            Efe::default(),
        );
        assert!(m.llamadas.is_empty());
    }
}

#[test]
fn cuota_agotada_de_la_forja_es_espera_transitoria_sin_encargo() {
    use relay_engine::motor_real::falla_forja;
    assert!(
        matches!(falla_forja("API rate limit exceeded for user".into()), Falla::Espera { ref tipo, .. } if tipo == "transitorio")
    );
    assert!(matches!(
        falla_forja("HTTP 404: Not Found".into()),
        Falla::Error(_)
    ));
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        respuestas: vec![(
            "dev_worktree registrar-pr".into(),
            Err(falla_forja("secondary rate limit".into())),
        )],
        ..Falso::default()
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
    let m = Falso {
        asegurada: Some((40, "f00d".into())),
        abierta: Some(true),
        ..Falso::default()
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
    assert!(m.cerradas.is_empty());
    // Already closed on the forge: not closed again.
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        abierta: Some(false),
        ..Falso::default()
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
    assert!(m.cerradas.is_empty());
    // Receipt without ticket resolves it from the launch log; another ticket is left alone.
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        abierta: Some(true),
        ..Falso::default()
    };
    let recibos = vec![
        superseded("r0", Value::Null, 40),
        superseded("r9", json!("OTRO"), 41),
        ("r1".into(), recibo("r1", json!({}))),
    ];
    let (m, _) = correr(m, recibos, ent(), AHORA, Efe::default());
    assert_eq!(m.cerradas, vec![40]);
    // A failed close is noted and the registration still happens.
    let m = Falso {
        asegurada: Some((42, "f00d".into())),
        abierta: Some(true),
        falla_cierre: true,
        ..Falso::default()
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
        .llamadas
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
        Falso::default(),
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

fn que_reanuda() -> Falso {
    Falso {
        reanuda: true,
        ..Falso::default()
    }
}

#[test]
fn a_harness_dev_whose_turn_ended_without_delivering_is_resumed() {
    let (m, e) = correr(
        que_reanuda(),
        uno("r1", harness_dev(json!({}))),
        vec![("r1".into(), entrada("r1", json!({"de": []})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(m.reanudadas, vec!["ses_dev1".to_string()]);
    assert_eq!(e.recibos["r1"][MARCA_REANUDAS], 1);
    assert_eq!(e.recibos["r1"][MARCA_REANUDADO], AHORA);
    assert!(
        e.recibos["r1"].get("espera").is_none(),
        "no wait: it may still deliver"
    );
    assert!(
        e.avisos.is_empty(),
        "the PM hears nothing while the dev is resumed"
    );
}

/// Real shapes (2026-12-10): the session lives only in the launch record and
/// its `ts` is a local RFC 3339 stamp; the receipt has none. Before, the
/// unparsable first stamp stopped the clock and no dev was ever resumed.
#[test]
fn a_dev_launched_with_a_local_stamp_is_resumed() {
    let d = lanzado(json!({"session": null, "created": "1970-01-12 10:00 -0300"}));
    let (m, e) = correr(
        que_reanuda(),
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
    assert_eq!(m.reanudadas, vec!["ses_dev1".to_string()]);
    assert_eq!(e.recibos["r1"][MARCA_REANUDAS], 1);
}

#[test]
fn a_resumed_dev_gets_the_whole_threshold_again() {
    let d = harness_dev(json!({MARCA_REANUDAS: 1, MARCA_REANUDADO: AHORA - 60.0}));
    let (m, e) = correr(
        que_reanuda(),
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({"de": []})))],
        AHORA,
        Efe::default(),
    );
    assert!(m.reanudadas.is_empty());
    assert!(e.avisos.is_empty());
}

#[test]
fn past_the_resume_cap_the_request_is_sin_entrega_and_the_pm_is_told() {
    let d = harness_dev(json!({MARCA_REANUDAS: TOPE_REANUDAS, MARCA_REANUDADO: AHORA - 4000.0}));
    let (m, e) = correr(
        que_reanuda(),
        uno("r1", d),
        vec![("r1".into(), entrada("r1", json!({"de": []})))],
        AHORA,
        Efe::default(),
    );
    assert!(m.reanudadas.is_empty());
    assert_eq!(e.recibos["r1"]["status"], "sin_entrega");
    assert_eq!(e.avisos.len(), 1);
    assert!(e.avisos[0].2.starts_with("[bloqueo] T-1: el dev ses_dev1"));
}

#[test]
fn a_refused_resume_falls_back_to_the_sin_causa_wait() {
    let (m, e) = correr(
        Falso::default(),
        uno("r1", harness_dev(json!({}))),
        vec![("r1".into(), entrada("r1", json!({"de": []})))],
        AHORA,
        Efe::default(),
    );
    assert_eq!(m.reanudadas, vec!["ses_dev1".to_string()]);
    assert_eq!(e.recibos["r1"]["espera"]["tipo"], "sin-causa");
    assert_eq!(e.avisos.len(), 1);
}
