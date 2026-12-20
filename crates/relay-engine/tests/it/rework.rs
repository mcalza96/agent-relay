//! REWORK-POR-MOTOR: una devolución de la revisión o del supervisor relanza
//! un dev nuevo con el rework armado; a la tercera ronda escala.
//!
//! La ronda sale de los eventos (`Devuelto`), nunca de un campo: el test
//! recorre rondas reales por el único escritor (arranca, entrega, abre PR,
//! firma, encola, devuelve) para que el tope se pruebe como se vive.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::estado::EscalationClass;
use relay_core::evento::{Actor, ApprovalSource, Evento, Instante, ReturnCause};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha};
use relay_core::testkit::repo::git as fixture;
use relay_engine::rework::{tras_devuelto, Obra, TOPE_RONDAS};
use serde_json::{json, Value};
use std::path::PathBuf;

const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PR_HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PM: &str = "PM-x";

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
}

fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
    std::fs::write(gestion.join("epic-x/STATUS.md"), "| T-1 | reported |\n").unwrap();
    fixture::init(
        &project,
        ".agent-relay/proyecto.toml",
        &format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": "T-1", "ticket": "T", "pm": PM, "project": project})
        ),
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/T-1.delivery"),
        json!({"id": "T-1", "ticket": "T", "branch": "dev/T", "base": COMMIT,
               "intento": "I-1", "session": "ses-1", "status": "delivered",
               "commit": COMMIT, "por": "dev-x"})
        .to_string(),
    )
    .unwrap();
    Caso { _d: d, root }
}

fn pid() -> PedidoId {
    PedidoId::nuevo("T-1").unwrap()
}

fn actor() -> Actor {
    Actor::nuevo("po").unwrap()
}

fn inst() -> Instante {
    Instante::nuevo("2026-12-20T00:00:00Z").unwrap()
}

fn registrar(c: &Caso, evento: &Evento) {
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let n = relay_log::next_event_id(&base).unwrap();
    relay_log::registrar(&mut base, evento, &format!("test#{n}"), None).unwrap();
}

/// `T-1` con PR registrada (`PrAbierta`) por el único escritor.
fn hasta_pr_abierta(c: &Caso) {
    use relay_core::ids::PedidoId;
    let ruta = relay_log::ruta_db(&c.root);
    let mut base = relay_log::conectar(&ruta).unwrap();
    let doc = |status: &str, con_pr: bool| {
        let mut d = json!({"id": "T-1", "ticket": "T", "branch": "dev/T",
                           "base": COMMIT, "intento": "I-1", "session": "ses-1",
                           "status": status, "commit": COMMIT, "por": "dev-x"});
        if con_pr {
            d["pr"] = json!(7);
            d["pr_head"] = json!(PR_HEAD);
        }
        d
    };
    for (status, con_pr) in [
        ("pending", false),
        ("lanzado", false),
        ("delivered", false),
        ("verified", false),
        ("registrado", true),
    ] {
        let datos = doc(status, con_pr);
        let n: i64 = base
            .query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0))
            .unwrap();
        relay_log::registrar_recibo(
            &mut base,
            &c.root,
            &PedidoId::nuevo("T-1").unwrap(),
            &datos,
            "2026-12-08T00:00:00Z",
            "dev-x",
            &format!("test#{n}"),
        )
        .unwrap();
    }
}

/// `T-1` hasta `EnColaMerge` por el único escritor: recibo, PR, firma y cola.
fn en_cola_de_merge(c: &Caso) {
    hasta_pr_abierta(c);
    let pedido = pid();
    let actor = actor();
    let en = inst();
    for evento in [
        Evento::Approved {
            pedido: pedido.clone(),
            head: Sha::nuevo(PR_HEAD).unwrap(),
            source: ApprovalSource::Pm,
            actor: actor.clone(),
            en: en.clone(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::EncoladaMerge { pedido, actor, en },
    ] {
        registrar(c, &evento);
    }
}

fn motivo_revision() -> String {
    "los revisores devuelven el head bbbbbb:\n\
     - inverso src/a.rs:12: borra sin reemplazo\n\
     - inverso src/b.rs:7: falta test"
        .to_string()
}

/// Dos lentes votaron sobre el head: `inverso` con 2 blocking, la otra sin
/// hallazgos blocking.
fn revisado(c: &Caso, lente: &str, n_hallazgos: u32, n_blocking: u32) {
    registrar(
        c,
        &Evento::Revisado {
            pedido: pid(),
            head: Sha::nuevo(PR_HEAD).unwrap(),
            lente: lente.to_string(),
            veredicto: if n_blocking > 0 { "devuelve" } else { "ok" }.to_string(),
            n_hallazgos,
            actor: Actor::nuevo("revisor").unwrap(),
            en: inst(),
            confidence: Some(relay_core::evento::Confidence::Medium),
            n_blocking,
        },
    );
}

fn devuelto(c: &Caso, causa: Option<ReturnCause>, motivo: &str) {
    registrar(
        c,
        &Evento::Devuelto {
            pedido: pid(),
            motivo: motivo.to_string(),
            actor: actor(),
            en: inst(),
            cause: causa,
        },
    );
}

fn tipos(c: &Caso) -> Vec<String> {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let mut consulta = base
        .prepare("SELECT tipo FROM eventos WHERE pedido = 'T-1' ORDER BY id")
        .unwrap();
    consulta
        .query_map([], |f| f.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn estado(c: &Caso) -> String {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_log::proyeccion::leer(&base, &pid())
        .unwrap()
        .expect("projection")
        .estado()
        .nombre()
        .to_string()
}

fn cola(c: &Caso) -> Vec<String> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&c.root));
    let mut v: Vec<String> = relay_log::show_queue(base.as_ref(), &c.root)
        .into_iter()
        .filter(|e| {
            e.data
                .get("prompt")
                .and_then(Value::as_str)
                .is_some_and(|p| p.contains("prompts-rework"))
        })
        .map(|e| e.name)
        .collect();
    v.sort();
    v
}

/// El lanzamiento del rework ocurrió: su fila de cola se consume.
fn lanzar_encolado(c: &Caso) {
    for sufijo in [".json", ".json.claim"] {
        let _ = std::fs::remove_file(c.root.join(".lanzar").join(format!("T-1{sufijo}")));
    }
}

/// Del `Encolado` del rework a un `Devuelto{review}` nuevo, por el único
/// escritor: el dev arranca, entrega, abre PR, firma, encola y es devuelto.
fn otra_ronda(c: &Caso, intento: &str, head: &str) {
    lanzar_encolado(c);
    let intento_id = IntentoId::nuevo(intento).unwrap();
    let head = Sha::nuevo(head).unwrap();
    let actor = actor();
    let en = inst();
    for evento in [
        Evento::Arrancado {
            pedido: pid(),
            intento: intento_id.clone(),
            sesion: SesionId::nuevo(format!("ses-{intento}")).unwrap(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Entregado {
            pedido: pid(),
            intento: intento_id,
            head: Sha::nuevo(PR_HEAD).unwrap(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::ARevision {
            pedido: pid(),
            arbol: ArbolId::nuevo("cccccccccccccccccccccccccccccccccccccccc").unwrap(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::PrAbierta {
            pedido: pid(),
            pr: NumeroPr::nuevo(7).unwrap(),
            head: head.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Approved {
            pedido: pid(),
            head: head.clone(),
            source: ApprovalSource::Pm,
            actor: actor.clone(),
            en: en.clone(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::EncoladaMerge {
            pedido: pid(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Devuelto {
            pedido: pid(),
            motivo: motivo_revision(),
            actor,
            en,
            cause: Some(ReturnCause::Review),
        },
    ] {
        registrar(c, &evento);
    }
}

/// (a) `Devuelto{review}` con 2 hallazgos: `Reintentado` y un prompt que cita
/// los dos `archivo:línea` del último `Revisado` blocking.
#[test]
fn una_devolucion_de_revision_relanza_y_el_prompt_cita_los_hallazgos() {
    let c = caso();
    en_cola_de_merge(&c);
    revisado(&c, "inverso", 2, 2);
    revisado(&c, "comportamiento", 0, 0);
    devuelto(&c, Some(ReturnCause::Review), &motivo_revision());
    assert_eq!(estado(&c), "Devuelto");

    let obra = tras_devuelto(&c.root, "T-1").unwrap();
    let Obra::Relanzado {
        intento,
        prompt,
        request,
    } = obra
    else {
        panic!("{obra:?}");
    };
    assert_eq!(intento, "I-2");
    assert_eq!(request, "T-1");
    assert!(
        tipos(&c).contains(&"Reintentado".to_string()),
        "{:?}",
        tipos(&c)
    );
    assert_eq!(estado(&c), "Encolado");
    let texto = std::fs::read_to_string(&prompt).unwrap();
    for esperado in [
        "src/a.rs:12",
        "src/b.rs:7",
        "borra sin reemplazo",
        "falta test",
    ] {
        assert!(texto.contains(esperado), "{esperado} missing in {texto}");
    }
    // La cola tiene el pedido con su mismo id: el intento nuevo vive en él.
    assert!(cola(&c).contains(&"T-1.json".to_string()), "{:?}", cola(&c));
}

/// (b) tercer `Devuelto` → `Escalated{ReworkNotConverging}`, sin lanzamiento.
#[test]
fn la_tercera_devolucion_escala_sin_relanzar() {
    let c = caso();
    en_cola_de_merge(&c);
    revisado(&c, "inverso", 2, 2);
    devuelto(&c, Some(ReturnCause::Review), &motivo_revision());
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    otra_ronda(&c, "I-2", "dddddddddddddddddddddddddddddddddddddddd");
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    otra_ronda(&c, "I-3", "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee");
    assert_eq!(TOPE_RONDAS, 3);
    let antes = cola(&c).len();
    assert_eq!(tras_devuelto(&c.root, "T-1").unwrap(), Obra::Escalado);
    assert_eq!(estado(&c), "Escalated");
    // Solo los dos Reintentado de las rondas previas: la tercera no relanza.
    assert_eq!(tipos(&c).iter().filter(|t| *t == "Reintentado").count(), 2);
    // Ningún lanzamiento nuevo: la cola no crece y no hay prompt de ronda 3.
    assert_eq!(cola(&c).len(), antes, "{:?}", cola(&c));
    assert!(!c.root.join(".lanzar/prompts-rework/T-1-r3.md").exists());
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let detalles: String = base
        .query_row(
            "SELECT datos FROM eventos WHERE pedido = 'T-1' AND tipo = 'Escalated'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    let detalles: Value = serde_json::from_str(&detalles).unwrap();
    assert_eq!(
        detalles["Escalated"]["class"],
        json!("rework_not_converging")
    );
}

/// (c) sin cupo de máquina el rework igual queda encolado: el lanzador lo
/// deja esperando en la cola de siempre, sin perderlo.
#[test]
fn sin_cupo_el_rework_queda_encolado_sin_perderse() {
    let c = caso();
    en_cola_de_merge(&c);
    revisado(&c, "inverso", 1, 1);
    devuelto(&c, Some(ReturnCause::Review), &motivo_revision());
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    assert!(cola(&c).contains(&"T-1.json".to_string()), "{:?}", cola(&c));
    // Con la máquina llena el tick no lanza, pero la fila sigue pendiente:
    // el rechazo por cupo es del lanzador, no del rework.
    let mut conteo = std::collections::HashMap::new();
    conteo.insert("g".to_string(), 12usize);
    let (puede, razon) = relay_engine::cupo::puede_lanzar(
        12,
        &conteo,
        "g",
        &|_: &str| false,
        &relay_engine::cupo::Recursos {
            disco_libre_gb: 100.0,
            memoria_baja: false,
        },
        20.0,
    );
    assert!(!puede, "sin cupo");
    assert!(
        razon.as_ref().is_some_and(|r| r.starts_with("sin cupo")),
        "{razon:?}"
    );
    assert!(cola(&c).contains(&"T-1.json".to_string()), "{:?}", cola(&c));
}

/// (d) un `Devuelto` sin causa (el rojo de merge) no entra por aquí: lo toma
/// ROJO-MERGE-A-DEV.
#[test]
fn un_devuelto_sin_causa_no_entra_al_rework() {
    let c = caso();
    en_cola_de_merge(&c);
    devuelto(&c, None, "el gate de merge quedó rojo");
    assert_eq!(tras_devuelto(&c.root, "T-1").unwrap(), Obra::Ignorado);
    assert_eq!(estado(&c), "Devuelto");
    assert!(
        !tipos(&c).contains(&"Reintentado".to_string()),
        "{:?}",
        tipos(&c)
    );
    assert!(cola(&c).is_empty(), "{:?}", cola(&c));
}

/// (e) `Devuelto{supervisor}` (la salida de `resolve return`) también relanza,
/// y el prompt lleva el motivo del supervisor.
#[test]
fn una_devolucion_del_supervisor_relanza_con_su_motivo() {
    let c = caso();
    hasta_pr_abierta(&c);
    registrar(
        &c,
        &Evento::Escalated {
            pedido: pid(),
            class: EscalationClass::ReviewersDisagree,
            detail: "los revisores no coinciden".to_string(),
            actor: actor(),
            en: inst(),
        },
    );
    devuelto(
        &c,
        Some(ReturnCause::Supervisor),
        "el head rompe la invariante I1",
    );
    let obra = tras_devuelto(&c.root, "T-1").unwrap();
    let Obra::Relanzado { prompt, .. } = obra else {
        panic!("{obra:?}");
    };
    let texto = std::fs::read_to_string(&prompt).unwrap();
    assert!(texto.contains("el head rompe la invariante I1"), "{texto}");
    assert!(texto.contains("## Motivo del supervisor"), "{texto}");
}
