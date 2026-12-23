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
use relay_engine::rework::{reaccionar_al_rojo_con, tras_devuelto, Obra, Reaccion, TOPE_RONDAS};
use serde_json::{json, Value};
use std::path::PathBuf;

const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PR_HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PM: &str = "PM-x";

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
    project: PathBuf,
    gestion: PathBuf,
}

fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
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
    let (directory, branch) = relay_engine_base::lanzamiento::ubicacion(&project, "T-1");
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": "T-1", "ticket": "T", "pm": PM, "project": project,
                   "directory": directory, "branch": branch, "base": COMMIT,
                   "rama_pr": "dev/T"})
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
    Caso {
        _d: d,
        root,
        project,
        gestion,
    }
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
    relay_log::registrar(&mut base, evento, relay_log::Origen::numerado("test"), None).unwrap();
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
            sin_revisores: None,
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

/// Del `Encolado` del rework a la cola de merge otra vez, por el único
/// escritor: el dev arranca, entrega, abre PR, firma y encola.
fn hasta_cola_de_nuevo(c: &Caso, intento: &str, head: &str) {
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
            sin_revisores: None,
        },
        Evento::EncoladaMerge {
            pedido: pid(),
            actor: actor.clone(),
            en: en.clone(),
        },
    ] {
        registrar(c, &evento);
    }
}

/// Del `Encolado` del rework a un `Devuelto{review}` nuevo, por el único
/// escritor: el dev arranca, entrega, abre PR, firma, encola y es devuelto.
fn otra_ronda(c: &Caso, intento: &str, head: &str) {
    hasta_cola_de_nuevo(c, intento, head);
    devuelto(c, Some(ReturnCause::Review), &motivo_revision());
}

/// From the rework `Encolado` to a fresh `Devuelto{conflict}`, through the
/// one writer: the dev starts, delivers, opens the PR, signs, enqueues
/// and clashes with main.
fn otro_choque(c: &Caso, intento: &str, head: &str) {
    hasta_cola_de_nuevo(c, intento, head);
    devuelto(
        c,
        Some(ReturnCause::Conflict),
        "conflicto de texto con main en src/a.rs al fusionar origin/main",
    );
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

/// (a2) una devolución del supervisor con motivo libre: el prompt lleva los
/// hallazgos `blocking` del archivo de veredicto de la lente sobre el head
/// devuelto (`x.rs:10` y su evidencia), no el renglón «sin archivo:línea»,
/// y el motivo del supervisor entra literal. Sin archivo de lente, el
/// respaldo es el parseo del motivo (test (a)).
#[test]
fn el_prompt_lleva_los_hallazgos_del_archivo_cuando_el_motivo_es_libre() {
    let c = caso();
    en_cola_de_merge(&c);
    revisado(&c, "comportamiento", 1, 1);
    let dir_rev = relay_engine::revisores::dir(&c.root);
    std::fs::create_dir_all(&dir_rev).unwrap();
    std::fs::write(
        dir_rev.join(format!(
            "{}.json",
            relay_engine::revisores::id("T-1", PR_HEAD, "comportamiento")
        )),
        json!({
            "pedido": "T-1",
            "head_revisado": PR_HEAD,
            "lente": "comportamiento",
            "veredicto": "devuelve",
            "hallazgos": [{
                "archivo": "x.rs", "linea": 10,
                "evidencia": "evidencia sintetica de la lente",
                "severity": "blocking",
            }],
        })
        .to_string(),
    )
    .unwrap();
    devuelto(
        &c,
        Some(ReturnCause::Supervisor),
        "motivo libre del supervisor sin ubicaciones",
    );
    let Obra::Relanzado { prompt, .. } = tras_devuelto(&c.root, "T-1").unwrap() else {
        panic!("no relanzado");
    };
    let texto = std::fs::read_to_string(&prompt).unwrap();
    for esperado in [
        "x.rs:10",
        "evidencia sintetica de la lente",
        "motivo libre del supervisor sin ubicaciones",
    ] {
        assert!(texto.contains(esperado), "{esperado} missing in {texto}");
    }
    assert!(
        !texto.contains("sin archivo:línea"),
        "el archivo de la lente manda sobre el motivo libre:\n{texto}"
    );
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

/// Two lens returns and one clash: the clash spends no round, so the third
/// return still relaunches instead of escalating, and the prompt shows
/// the new count.
#[test]
fn dos_devoluciones_de_lentes_y_un_choque_relanza_sin_escalar() {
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
    otro_choque(&c, "I-3", "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee");
    // The new count: two lens returns; the clash is not a round.
    assert_eq!(relay_engine::rework::ronda(&c.root, "T-1").unwrap(), 2);
    let obra = tras_devuelto(&c.root, "T-1").unwrap();
    let Obra::Relanzado {
        intento, prompt, ..
    } = obra
    else {
        panic!("{obra:?}");
    };
    assert_eq!(intento, "I-4");
    assert_eq!(estado(&c), "Encolado");
    assert!(
        !tipos(&c).contains(&"Escalated".to_string()),
        "{:?}",
        tipos(&c)
    );
    let texto = std::fs::read_to_string(&prompt).unwrap();
    assert!(texto.contains("(ronda 2 de 3)"), "{texto}");
    assert!(texto.contains("## Conflicto con main"), "{texto}");
}

/// Three lens returns with a clash in between: the clash neither spends
/// nor resets a round, so the third lens return escalates.
#[test]
fn tres_devoluciones_de_lentes_con_un_choque_en_medio_escalan() {
    let c = caso();
    en_cola_de_merge(&c);
    revisado(&c, "inverso", 2, 2);
    devuelto(&c, Some(ReturnCause::Review), &motivo_revision());
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    otro_choque(&c, "I-2", "dddddddddddddddddddddddddddddddddddddddd");
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    otra_ronda(&c, "I-3", "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee");
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    otra_ronda(&c, "I-4", "ffffffffffffffffffffffffffffffffffffffff");
    assert_eq!(tras_devuelto(&c.root, "T-1").unwrap(), Obra::Escalado);
    assert_eq!(estado(&c), "Escalated");
    // Only the relaunches of I-2, I-3 and I-4: the third lens return does
    // not relaunch.
    assert_eq!(tipos(&c).iter().filter(|t| *t == "Reintentado").count(), 3);
}

/// Three clashes with main: the third escalates on the rework path and
/// the motive names the clashes.
#[test]
fn tres_choques_con_main_escalan_nombrando_los_choques() {
    let c = caso();
    en_cola_de_merge(&c);
    devuelto(
        &c,
        Some(ReturnCause::Conflict),
        "conflicto de texto con main en src/a.rs al fusionar origin/main",
    );
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    otro_choque(&c, "I-2", "dddddddddddddddddddddddddddddddddddddddd");
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    otro_choque(&c, "I-3", "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee");
    assert_eq!(tras_devuelto(&c.root, "T-1").unwrap(), Obra::Escalado);
    assert_eq!(estado(&c), "Escalated");
    assert_eq!(tipos(&c).iter().filter(|t| *t == "Reintentado").count(), 2);
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let datos: String = base
        .query_row(
            "SELECT datos FROM eventos WHERE pedido = 'T-1' AND tipo = 'Escalated'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    assert!(datos.contains("fueron choques con main"), "{datos}");
    assert!(
        datos.contains("conflictos de texto con origin/main"),
        "{datos}"
    );
}

/// Drives `T-1` to the third-return escalation (`Escalated`), like
/// `la_tercera_devolucion_escala_sin_relanzar`, without repeating its asserts.
fn hasta_escalado_por_tercera(c: &Caso) {
    en_cola_de_merge(c);
    revisado(c, "inverso", 2, 2);
    devuelto(c, Some(ReturnCause::Review), &motivo_revision());
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    otra_ronda(c, "I-2", "dddddddddddddddddddddddddddddddddddddddd");
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    otra_ronda(c, "I-3", "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee");
    assert_eq!(tras_devuelto(&c.root, "T-1").unwrap(), Obra::Escalado);
    assert_eq!(estado(c), "Escalated");
}

/// A supervisor return answering the round-3 escalation relaunches one extra
/// round past the cap, with the supervisor's motive in the prompt and no
/// "ronda 4 de 3" wording.
#[test]
fn la_devolucion_del_supervisor_tras_escalar_relanza_una_vuelta_extra() {
    let c = caso();
    hasta_escalado_por_tercera(&c);
    devuelto(
        &c,
        Some(ReturnCause::Supervisor),
        "vuelta extra: corrige la invariante I1",
    );
    let obra = tras_devuelto(&c.root, "T-1").unwrap();
    let Obra::Relanzado {
        intento,
        prompt,
        request,
    } = obra
    else {
        panic!("{obra:?}");
    };
    assert_eq!(intento, "I-4");
    assert_eq!(request, "T-1");
    assert_eq!(estado(&c), "Encolado");
    assert!(cola(&c).contains(&"T-1.json".to_string()), "{:?}", cola(&c));
    let texto = std::fs::read_to_string(&prompt).unwrap();
    assert!(
        texto.contains("vuelta extra: corrige la invariante I1"),
        "{texto}"
    );
    assert!(
        texto.contains("vuelta extra pedida por el supervisor"),
        "{texto}"
    );
    assert!(!texto.contains("ronda 4 de 3"), "{texto}");
}

/// A late lens verdict (`Revisado`) landing between the `Escalated` and
/// the supervisor's `Devuelto` does not hide that the return answers the
/// escalation: the extra round still relaunches.
#[test]
fn la_vuelta_extra_reconoce_un_revisado_atrasado_tras_escalar() {
    let c = caso();
    hasta_escalado_por_tercera(&c);
    revisado(&c, "inverso", 1, 1);
    devuelto(
        &c,
        Some(ReturnCause::Supervisor),
        "vuelta extra: corrige la invariante I1",
    );
    let obra = tras_devuelto(&c.root, "T-1").unwrap();
    assert!(
        matches!(obra, Obra::Relanzado { ref intento, .. } if intento == "I-4"),
        "{obra:?}"
    );
    assert_eq!(estado(&c), "Encolado");
}

/// The extra round returned again (by a lens) escalates again, with no
/// further launch: the cap did not move.
#[test]
fn la_vuelta_extra_devuelta_por_una_lente_escala_sin_relanzar() {
    let c = caso();
    hasta_escalado_por_tercera(&c);
    devuelto(
        &c,
        Some(ReturnCause::Supervisor),
        "vuelta extra: corrige la invariante I1",
    );
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { intento, .. } if intento == "I-4"
    ));
    otra_ronda(&c, "I-4", FUSION);
    let antes = cola(&c).len();
    assert_eq!(tras_devuelto(&c.root, "T-1").unwrap(), Obra::Escalado);
    assert_eq!(estado(&c), "Escalated");
    // Solo I-2, I-3 y la vuelta extra I-4: la segunda devolución no relanza.
    assert_eq!(tipos(&c).iter().filter(|t| *t == "Reintentado").count(), 3);
    assert_eq!(cola(&c).len(), antes, "{:?}", cola(&c));
}

/// With three failed attempts the failure circuit still refuses the new
/// attempt, even for a supervisor return answering an escalation.
#[test]
fn con_tres_intentos_fallidos_la_vuelta_del_supervisor_no_relanza() {
    let c = caso();
    en_cola_de_merge(&c);
    // I-1 was delivered (its end is Exito): this return adds no failure.
    devuelto(&c, Some(ReturnCause::Review), &motivo_revision());
    // Three attempts that fall without delivering: each `merge_red` return
    // from `Trabajando` liquidates its attempt as Fallo.
    for intento in ["I-2", "I-3", "I-4"] {
        registrar(
            &c,
            &Evento::Reintentado {
                pedido: pid(),
                intento: IntentoId::nuevo(intento).unwrap(),
                base: Sha::nuevo(COMMIT).unwrap(),
                actor: actor(),
                en: inst(),
            },
        );
        registrar(
            &c,
            &Evento::Arrancado {
                pedido: pid(),
                intento: IntentoId::nuevo(intento).unwrap(),
                sesion: SesionId::nuevo(format!("ses-{intento}")).unwrap(),
                actor: actor(),
                en: inst(),
            },
        );
        devuelto(&c, Some(ReturnCause::MergeRed), "rojo del gate de entrega");
    }
    registrar(
        &c,
        &Evento::Escalated {
            pedido: pid(),
            class: EscalationClass::ReworkNotConverging,
            detail: "tres fallos".to_string(),
            actor: actor(),
            en: inst(),
        },
    );
    devuelto(&c, Some(ReturnCause::Supervisor), "intenta una vez más");
    // relay-core's circuit rejects a fresh `Reintentado` untouched.
    {
        let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let err = relay_log::registrar(
            &mut base,
            &Evento::Reintentado {
                pedido: pid(),
                intento: IntentoId::nuevo("I-5").unwrap(),
                base: Sha::nuevo(COMMIT).unwrap(),
                actor: actor(),
                en: inst(),
            },
            relay_log::Origen::numerado("test"),
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("cortacircuito"), "{err}");
    }
    let antes = tipos(&c).iter().filter(|t| *t == "Reintentado").count();
    assert_eq!(antes, 3);
    assert_eq!(tras_devuelto(&c.root, "T-1").unwrap(), Obra::Escalado);
    assert_eq!(estado(&c), "Escalated");
    assert_eq!(
        tipos(&c).iter().filter(|t| *t == "Reintentado").count(),
        antes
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
    let (puede, razon) = relay_engine_base::cupo::hay_cupo(12, 12);
    assert!(!puede, "sin cupo");
    assert!(
        razon.as_ref().is_some_and(|r| r.starts_with("sin cupo")),
        "{razon:?}"
    );
    assert!(cola(&c).contains(&"T-1.json".to_string()), "{:?}", cola(&c));
}

/// (d) un `Devuelto` sin causa y sin rojo de merge previo no entra: no hay
/// vuelta que el motor sepa corregir.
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

/// Puerto nulo para preguntar por el pedido abierto sin sesiones.
struct SinPuerto;
impl relay_engine::lanzador::encolar::Puerto for SinPuerto {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        None
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        None
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

/// Entre `Devuelto` y `Reintentado`, con el rework en camino, el ticket
/// ya tiene pedido abierto: ni un lanzamiento a mano ni el automático
/// cuelan otro. Un `Devuelto` que nadie va a relanzar (sin causa) no
/// retiene el ticket.
#[test]
fn entre_devuelto_y_reintentado_el_ticket_no_se_lanza_dos_veces() {
    use relay_engine::lanzador::encolar::abierto_sin;
    let c = caso();
    en_cola_de_merge(&c);
    revisado(&c, "inverso", 2, 2);
    devuelto(&c, Some(ReturnCause::Review), &motivo_revision());
    assert_eq!(estado(&c), "Devuelto");
    assert!(relay_engine::rework::devuelto_con_rework_en_camino(
        &c.root, "T-1"
    ));
    assert_eq!(
        abierto_sin(&c.root, "T", false, &SinPuerto, None),
        Some("T-1".to_string()),
        "con el rework en camino, un lanzamiento sin --retry se rechaza"
    );
    assert_eq!(
        abierto_sin(&c.root, "T", true, &SinPuerto, None),
        None,
        "con --retry sigue el camino de hoy"
    );
    // Y el rework mismo, cuando el motor lo arma, deja un solo vivo.
    assert!(matches!(
        tras_devuelto(&c.root, "T-1").unwrap(),
        Obra::Relanzado { .. }
    ));
    assert_eq!(
        abierto_sin(&c.root, "T", false, &SinPuerto, None),
        Some("T-1".to_string())
    );

    let c = caso();
    en_cola_de_merge(&c);
    devuelto(&c, None, "el gate de merge quedó rojo");
    assert_eq!(estado(&c), "Devuelto");
    assert!(!relay_engine::rework::devuelto_con_rework_en_camino(
        &c.root, "T-1"
    ));
    assert_eq!(
        abierto_sin(&c.root, "T", true, &SinPuerto, None),
        None,
        "un devuelto que nadie relanza no bloquea su ticket para siempre: \
         sin rework en camino, el --retry de hoy lo libera"
    );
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

/// A request launched without a PM of its own (the PO's) relaunches its
/// rework under the PO's mailbox: the role name `po` has no session, and
/// with sessions registered the launch used to refuse it (2026-12-21,
/// #2230 and #2231 escalated as unclassified_failure).
#[test]
fn el_rework_de_un_pedido_sin_pm_lo_pide_el_buzon_del_po() {
    let c = caso();
    let log = std::fs::read_to_string(c.root.join(".lanzar/log")).unwrap();
    let mut entrada: Value = serde_json::from_str(log.trim()).unwrap();
    entrada.as_object_mut().unwrap().remove("pm");
    std::fs::write(c.root.join(".lanzar/log"), format!("{entrada}\n")).unwrap();
    std::fs::write(
        c.root.join(".pm-sessions.json"),
        json!({"claude": {"session": "ses-po"}}).to_string(),
    )
    .unwrap();
    hasta_pr_abierta(&c);
    devuelto(&c, Some(ReturnCause::Review), &motivo_revision());
    let obra = tras_devuelto(&c.root, "T-1").unwrap();
    assert!(matches!(obra, Obra::Relanzado { .. }), "{obra:?}");
}

const FUSION: &str = "ffffffffffffffffffffffffffffffffffffffff";

/// One red merge row for `PR_HEAD` in the queue, plus its red
/// `GateTerminado` (the verdict that returns the order without a `Devuelto`
/// of its own). `log` is the run output the row cites, when given.
fn gate_rojo(c: &Caso, detalle: &str, fallos: &[&str], log: Option<&str>) {
    let ruta_log = log.map(|cuerpo| {
        let dir = c.gestion.join(".sesiones/logs");
        std::fs::create_dir_all(&dir).unwrap();
        let ruta = dir.join("gate.log");
        std::fs::write(&ruta, cuerpo).unwrap();
        ruta
    });
    let log_txt = ruta_log
        .as_ref()
        .map(|r| r.display().to_string())
        .unwrap_or_default();
    let fila = json!({
        "id": "G-1",
        "proyecto": c.project.display().to_string(),
        "tipo": "merge",
        "pr": 7,
        "head": PR_HEAD,
        "sha": PR_HEAD,
        "fusion": FUSION,
        "estado": "rojo",
        "veredicto": {"estado": "rojo", "detalle": detalle, "ts": 1.0},
        "fallos": fallos,
        "log": log_txt,
    });
    let dir = c.gestion.join(".sesiones");
    std::fs::create_dir_all(&dir).unwrap();
    let ruta = dir.join("gate-cola.jsonl");
    let mut texto = std::fs::read_to_string(&ruta).unwrap_or_default();
    texto.push_str(&fila.to_string());
    texto.push('\n');
    std::fs::write(&ruta, texto).unwrap();
    // The gate book row of the run: the log path and failed tests live there.
    relay_log::gate::record_at(
        &c.gestion,
        &json!({
            "inicio": "2026-12-20T00:00:00Z",
            "proyecto": "app",
            "pr": 7,
            "sha": FUSION,
            "etapa": "mergear",
            "resultado": "rojo",
            "fallos": fallos,
            "log": log_txt,
        }),
    )
    .unwrap();
    registrar(
        c,
        &Evento::GateTerminado {
            pedido: pid(),
            head: Sha::nuevo(PR_HEAD).unwrap(),
            verde: false,
            actor: Actor::nuevo("gate-cola").unwrap(),
            en: inst(),
        },
    );
}

/// One red delivery row for the order in the queue, plus its book row:
/// the delivery gate's red over `COMMIT`, with no `GateTerminado` (the
/// gate records this return as a `Devuelto` itself). Returns the log path.
fn gate_rojo_entrega(c: &Caso, detalle: &str, fallos: &[&str], log: Option<&str>) -> String {
    let ruta_log = log.map(|cuerpo| {
        let dir = c.gestion.join(".sesiones/logs");
        std::fs::create_dir_all(&dir).unwrap();
        let ruta = dir.join("gate-entrega.log");
        std::fs::write(&ruta, cuerpo).unwrap();
        ruta
    });
    let log_txt = ruta_log
        .as_ref()
        .map(|r| r.display().to_string())
        .unwrap_or_default();
    let fila = json!({
        "id": "G-9",
        "proyecto": c.project.display().to_string(),
        "tipo": "entrega",
        "sha": COMMIT,
        "estado": "rojo",
        "veredicto": {"estado": "rojo", "detalle": detalle, "ts": 1.0},
        "fallos": fallos,
        "log": log_txt,
        "request_id": "T-1",
        "root": c.root.display().to_string(),
    });
    let dir = c.gestion.join(".sesiones");
    std::fs::create_dir_all(&dir).unwrap();
    let ruta = dir.join("gate-cola.jsonl");
    let mut texto = std::fs::read_to_string(&ruta).unwrap_or_default();
    texto.push_str(&fila.to_string());
    texto.push('\n');
    std::fs::write(&ruta, texto).unwrap();
    relay_log::gate::record_at(
        &c.gestion,
        &json!({
            "inicio": "2026-12-20T00:00:00Z",
            "proyecto": "app",
            "sha": COMMIT,
            "etapa": "entrega",
            "resultado": "rojo",
            "fallos": fallos,
            "log": log_txt,
        }),
    )
    .unwrap();
    log_txt
}

/// A fake `relay` that records its argv, for the retouch's re-delivery.
/// Through testkit's `write_double`: a `.sh` by path is not spawnable
/// on Windows; there it is `relay-falso.cmd`, one batch echo per argv
/// word plus the cwd.
fn relay_falso(c: &Caso) -> (PathBuf, PathBuf) {
    let registro = c._d.path().join("argv.txt");
    let chivato = relay_core::testkit::bin::write_double(
        c._d.path(),
        "relay-falso",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\npwd >> {}\n",
            registro.display(),
            registro.display()
        ),
        &format!(
            "@echo off\n\
             > \"{}\" echo %1\n\
             >> \"{}\" echo %2\n\
             >> \"{}\" echo %3\n\
             >> \"{}\" echo %4\n\
             >> \"{}\" echo %5\n\
             >> \"{}\" echo %6\n\
             >> \"{}\" echo %7\n\
             >> \"{}\" echo %CD%\n",
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display()
        ),
    );
    (chivato, registro)
}

/// (a) red only in a `[retoque] fases` phase: the motor retouches, commits and
/// delivers again; no dev is launched.
#[test]
fn un_rojo_solo_mecanico_se_retoca_y_se_reentrega_sin_dev() {
    let c = caso();
    std::fs::write(
        c.project.join(".agent-relay/proyecto.toml"),
        format!(
            "gestion = '{}'\n[retoque]\ncomandos = [\"printf 'retoque\\\\n' >> a.txt\"]\n\
             fases = [\"cargo fmt --check\"]\n",
            c.gestion.display()
        ),
    )
    .unwrap();
    let (dir, _) = relay_engine_base::lanzamiento::ubicacion(&c.project, "T-1");
    std::fs::create_dir_all(&dir).unwrap();
    relay_core::testkit::repo::git::init(&dir, "a.txt", "uno\n").unwrap();
    let (chivato, registro) = relay_falso(&c);
    en_cola_de_merge(&c);
    gate_rojo(
        &c,
        "gate rechazado (1); se conserva el worktree; fase roja: cargo fmt --check",
        &[],
        Some(
            "[gate] fase 1/1: cargo fmt --check\n\
             [fase-roja] cargo fmt --check\n\
             Diff in src/a.rs at line 3\n",
        ),
    );
    assert_eq!(estado(&c), "Devuelto");

    let obra = reaccionar_al_rojo_con(&c.root, "T-1", &chivato, &|_, _, _, _| {
        panic!("a mechanical red must not requeue the same head")
    })
    .unwrap();
    let Reaccion::Retocado { commit, entregado } = obra else {
        panic!("{obra:?}");
    };
    assert_eq!(entregado, 0);
    let argv: Vec<String> = std::fs::read_to_string(&registro)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        argv,
        vec![
            "dev_worktree".to_string(),
            "entregar".to_string(),
            c.root.display().to_string(),
            "--pedido".to_string(),
            "T-1".to_string(),
            "--commit".to_string(),
            commit.clone(),
            dir.display().to_string(),
        ]
    );
    // The fix-up commit carries the request trailer.
    let mensaje = relay_core::testkit::repo::git::run(&dir, &["log", "-1", "--format=%B"]);
    assert!(mensaje.contains("Retoque: T-1"), "{mensaje}");
    // No dev: no Reintentado and nothing new in the launch queue.
    assert!(
        !tipos(&c).contains(&"Reintentado".to_string()),
        "{:?}",
        tipos(&c)
    );
    assert!(cola(&c).is_empty(), "{:?}", cola(&c));
}

/// (b) red in tests: `Reintentado` and a prompt naming the failing test, the
/// red phase, F and the head.
#[test]
fn un_rojo_en_tests_relanza_con_el_test_que_falla() {
    let c = caso();
    en_cola_de_merge(&c);
    gate_rojo(
        &c,
        "gate rechazado (1); se conserva el worktree; tests fallidos: foo::bar",
        &["foo::bar"],
        Some(
            "[gate] fase 1/1: cargo test --lib\n\
             [fase-roja] cargo test --lib\n\
             test foo::bar ... FAILED\n",
        ),
    );
    let obra = tras_devuelto(&c.root, "T-1").unwrap();
    let Obra::Relanzado {
        intento, prompt, ..
    } = obra
    else {
        panic!("{obra:?}");
    };
    assert_eq!(intento, "I-2");
    let texto = std::fs::read_to_string(&prompt).unwrap();
    for esperado in [
        "foo::bar",
        "cargo test --lib",
        FUSION,
        PR_HEAD,
        "## Rojo del gate de merge",
        "test foo::bar ... FAILED",
    ] {
        assert!(texto.contains(esperado), "{esperado} missing in {texto}");
    }
    assert_eq!(estado(&c), "Encolado");
}

/// A delivery-gate red (no `GateTerminado`, the return recorded as a
/// `Devuelto` with the gate-red cause) takes the one reaction minus the
/// merge dictamen: the re-queue effect must never run, and the prompt
/// carries the delivery red's tests, phase and log path.
#[test]
fn un_rojo_de_entrega_reacciona_sin_dictamen_de_merge() {
    let c = caso();
    en_cola_de_merge(&c);
    let ruta_log = gate_rojo_entrega(
        &c,
        "tests fallidos: foo::bar",
        &["foo::bar"],
        Some(
            "[gate] fase 1/1: cargo test --lib\n\
             [fase-roja] cargo test --lib\n\
             test foo::bar ... FAILED\n",
        ),
    );
    devuelto(&c, Some(ReturnCause::MergeRed), "tests fallidos: foo::bar");
    assert_eq!(estado(&c), "Devuelto");
    let (chivato, _registro) = relay_falso(&c);
    let obra =
        relay_engine::rework::reaccionar_al_rojo_con(&c.root, "T-1", &chivato, &|_, _, _, _| {
            panic!("a delivery red must not requeue a merge head")
        })
        .unwrap();
    let Reaccion::Rework(Obra::Relanzado { prompt, .. }) = obra else {
        panic!("{obra:?}");
    };
    let texto = std::fs::read_to_string(&prompt).unwrap();
    for esperado in [
        "## Rojo del gate de entrega",
        "foo::bar",
        "cargo test --lib",
        COMMIT,
        ruta_log.as_str(),
        "test foo::bar ... FAILED",
    ] {
        assert!(texto.contains(esperado), "{esperado} missing in {texto}");
    }
    assert_eq!(estado(&c), "Encolado");
}

/// A merge red from an earlier round never answers for a later red delivery:
/// the rework carries the delivery's own detail.
#[test]
fn una_entrega_roja_tras_un_rojo_de_merge_lleva_su_propio_detalle() {
    let c = caso();
    en_cola_de_merge(&c);
    let (chivato, _registro) = relay_falso(&c);
    let reaccionar = || {
        relay_engine::rework::reaccionar_al_rojo_con(&c.root, "T-1", &chivato, &|_, _, _, _| {
            panic!("neither red may requeue the same head")
        })
        .unwrap()
    };
    gate_rojo(
        &c,
        "tests fallidos: viejo::rojo",
        &["viejo::rojo"],
        Some("[fase-roja] cargo test --lib\ntest viejo::rojo ... FAILED\n"),
    );
    let primera = reaccionar();
    assert!(
        matches!(primera, Reaccion::Rework(Obra::Relanzado { .. })),
        "{primera:?}"
    );

    hasta_cola_de_nuevo(&c, "I-2", PR_HEAD);
    gate_rojo_entrega(
        &c,
        "tests fallidos: foo::bar",
        &["foo::bar"],
        Some("[fase-roja] cargo test --lib\ntest foo::bar ... FAILED\n"),
    );
    devuelto(&c, Some(ReturnCause::MergeRed), "tests fallidos: foo::bar");
    let segunda = reaccionar();
    let Reaccion::Rework(Obra::Relanzado { prompt, .. }) = segunda else {
        panic!("{segunda:?}");
    };
    let texto = std::fs::read_to_string(&prompt).unwrap();
    assert!(texto.contains("## Rojo del gate de entrega"), "{texto}");
    assert!(texto.contains("foo::bar"), "{texto}");
    assert!(!texto.contains("viejo::rojo"), "{texto}");
}

/// (c) conflict: `Reintentado` and a prompt with the files and the order to
/// merge `origin/main`.
#[test]
fn un_conflicto_relanza_con_los_archivos_y_la_orden_de_fusionar_main() {
    let c = caso();
    en_cola_de_merge(&c);
    devuelto(
        &c,
        Some(ReturnCause::Conflict),
        "el PR #7 atrasa origin/main con conflictos de texto (src/a.rs, src/b.rs): \
         ponla al día y vuelve a registrar. Archivos: src/a.rs, src/b.rs.",
    );
    let obra = tras_devuelto(&c.root, "T-1").unwrap();
    let Obra::Relanzado { prompt, .. } = obra else {
        panic!("{obra:?}");
    };
    let texto = std::fs::read_to_string(&prompt).unwrap();
    for esperado in [
        "src/a.rs",
        "src/b.rs",
        "## Conflicto con main",
        "git merge origin/main",
    ] {
        assert!(texto.contains(esperado), "{esperado} missing in {texto}");
    }
}

/// (d) the third red escalates instead of relaunching.
#[test]
fn el_tercer_rojo_de_merge_escala() {
    let c = caso();
    en_cola_de_merge(&c);
    for (n, intento) in [(1, None), (2, Some("I-2"))] {
        if let Some(intento) = intento {
            hasta_cola_de_nuevo(&c, intento, PR_HEAD);
        }
        gate_rojo(
            &c,
            "gate rechazado (1); se conserva el worktree; tests fallidos: foo::bar",
            &["foo::bar"],
            Some("[fase-roja] cargo test --lib\n"),
        );
        assert!(
            matches!(
                tras_devuelto(&c.root, "T-1").unwrap(),
                Obra::Relanzado { .. }
            ),
            "ronda {n}"
        );
    }
    hasta_cola_de_nuevo(&c, "I-3", PR_HEAD);
    gate_rojo(
        &c,
        "gate rechazado (1); se conserva el worktree; tests fallidos: foo::bar",
        &["foo::bar"],
        Some("[fase-roja] cargo test --lib\n"),
    );
    let antes = cola(&c).len();
    assert_eq!(tras_devuelto(&c.root, "T-1").unwrap(), Obra::Escalado);
    assert_eq!(estado(&c), "Escalated");
    assert_eq!(cola(&c).len(), antes, "{:?}", cola(&c));
}

/// A red main already had is accepted by the merge: no dev is launched for it.
#[test]
fn un_rojo_heredado_de_main_no_relanza() {
    let c = caso();
    en_cola_de_merge(&c);
    gate_rojo(
        &c,
        "gate rechazado (1); se conserva el worktree",
        &[],
        Some("[fase-roja] sh lint.sh\n"),
    );
    // The gate book marks the stopping phase as inherited from the base.
    relay_log::gate::record_at(
        &c.gestion,
        &json!({
            "inicio": "2026-12-20T00:00:01Z",
            "proyecto": "app",
            "pr": 7,
            "sha": FUSION,
            "etapa": "mergear",
            "resultado": "ok",
            "fase_heredada": "sh lint.sh",
        }),
    )
    .unwrap();
    assert_eq!(tras_devuelto(&c.root, "T-1").unwrap(), Obra::Ignorado);
    assert_eq!(estado(&c), "Devuelto");
    assert!(
        !tipos(&c).contains(&"Reintentado".to_string()),
        "{:?}",
        tipos(&c)
    );
    assert!(cola(&c).is_empty(), "{:?}", cola(&c));
}

/// AVISO-DESCARTE-FALSO: a returned predecessor whose rework is on its way
/// reads `superseded` on its receipt but is not discarded for the order that
/// waits on it. A return nobody relaunches is.
#[test]
fn a_returned_predecessor_with_its_rework_on_the_way_is_not_discarded() {
    use relay_engine::launch_check::{rechazo_de_pedido, Rechazo};
    let discarded = |cause: Option<ReturnCause>| {
        let c = caso();
        std::fs::write(
            c.gestion.join("epic-x/STATUS.md"),
            "| Ticket | PM | Depende | Estado | Nota | Archivo | Actualizado |\n\
             |---|---|---|---|---|---|---|\n\
             | T | PM-x | — | pending | — | — | — |\n\
             | D | PM-x | depende: T | pending | — | — | — |\n",
        )
        .unwrap();
        en_cola_de_merge(&c);
        revisado(&c, "inverso", 2, 2);
        devuelto(&c, cause, &motivo_revision());
        assert_eq!(estado(&c), "Devuelto");
        // The receipt text a return leaves (`revisar_aplicar`).
        relay_log::conectar(&relay_log::ruta_db(&c.root))
            .unwrap()
            .execute(
                "UPDATE recibos SET datos = json_set(datos, '$.status', 'superseded')",
                [],
            )
            .unwrap();
        match rechazo_de_pedido(&c.gestion, "D--1", Some("D"), false) {
            Some(Rechazo::Abiertos {
                abiertas,
                descartadas,
            }) => {
                assert_eq!(abiertas, ["T"], "D keeps waiting on T");
                descartadas
            }
            otro => panic!("D waits on T: {otro:?}"),
        }
    };
    assert!(discarded(Some(ReturnCause::Review)).is_empty());
    assert_eq!(discarded(None), ["T"]);
}
