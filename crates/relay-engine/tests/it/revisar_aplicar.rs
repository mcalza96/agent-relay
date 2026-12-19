//! MOTOR-REVISAR native: `revisar` writes the verdict on the receipt and,
//! with `ok`, retries the auto-merge over the PR's registered head.
//! Replaces `test_motor_revisar` (devuelve/ok/cli),
//! `test_merge_sin_segunda_revision::test_revisar_ok_sigue_disparando_merge_si_cumple`,
//! `test_merge_head_de_la_pr::test_revisar_ok_encola_el_pr_head_no_el_commit_del_dev`
//! and `test_merge_candados_reintento::test_04_revisar_ok_pasa_el_head_de_la_pr_no_el_del_dev`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_core::testkit::repo::git as fixture;
use relay_engine::merge_auto::{encolar_listas, Resultado, Veredicto};
use relay_engine::revisar_aplicar::{revisar, Hecho, Revision};
use relay_git::arbol::{Git, GitCli};
use relay_notify::mailbox::Mailbox;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PR_HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PM: &str = "PM-x";

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
    gestion: PathBuf,
}

fn caso(recibo: Option<Value>) -> Caso {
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
    // Su propio HEAD: sin repo propio, git sube al checkout que contiene el
    // tempdir y `main` deja de ser la config del proyecto de prueba.
    relay_core::testkit::repo::git::init(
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
    if let Some(r) = recibo {
        std::fs::write(root.join(".lanzar/T-1.delivery"), r.to_string()).unwrap();
    }
    Caso {
        _d: d,
        root,
        gestion,
    }
}

fn como(c: &Caso, por: &str, veredicto: &str, motivo: &str, causa: &str) -> Result<Hecho, String> {
    revisar(&Revision {
        root: &c.root,
        id: "T-1",
        veredicto,
        motivo,
        causa,
        por,
        git: &GitCli,
        forja: &FalsoGitHub::default(),
        relay: Path::new("/no/existe/bin/relay"),
    })
}

/// FLUJO-COLA-AL-MOTOR: `revisar` only wakes the drainer; the drainer's
/// sweep is the one enqueue decision. One verdict per PR it evaluated.
fn drenar(c: &Caso) -> Vec<(u64, Veredicto)> {
    encolar_listas(
        &c.root,
        &GitCli,
        &FalsoGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap()
}

fn recibo(c: &Caso) -> Value {
    // FUENTE-UNICA-R4: row first (batch gap-fill inside relay-log), then file.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&c.root));
    if let Ok(pid) = relay_core::ids::PedidoId::nuevo("T-1") {
        if let Ok(docs) = relay_log::mostrar_recibos(base.as_ref(), &c.root, &[pid]) {
            if let Some(Some(v)) = docs.get("T-1") {
                return v.clone();
            }
        }
    }
    serde_json::from_str(&std::fs::read_to_string(c.root.join(".lanzar/T-1.delivery")).unwrap())
        .unwrap()
}

/// Was `test_motor_revisar::test_devuelve_no_escribe_tablero`: the verdict
/// lands on the receipt and the `Devuelto` event moves the projection; the
/// board is untouched and no manual recipe is printed (the derived board
/// already shows the request as returned from the receipt revision).
#[test]
fn devuelve_writes_the_verdict_without_a_recipe_and_leaves_the_board() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    let antes = std::fs::read(c.gestion.join("epic-x/STATUS.md")).unwrap();
    let hecho = como(&c, PM, "devuelve", "faltó evidencia", "revision-calidad").unwrap();
    let r = &recibo(&c)["revision"];
    assert_eq!(
        (
            &r["veredicto"],
            &r["commit"],
            &r["por"],
            &r["motivo"],
            &r["causa"]
        ),
        (
            &json!("devuelve"),
            &json!(COMMIT),
            &json!(PM),
            &json!("faltó evidencia"),
            &json!("revision-calidad")
        )
    );
    assert!(r["fecha"].as_str().unwrap().ends_with("+00:00"), "{r}");
    // The closed cause rides on the receipt top level (like `descartar`),
    // so the typed `Devuelto` a later supersede derives carries it; the row
    // restates the recorded verdict (`alcanza`): no manual recipe.
    assert_eq!(recibo(&c)["causa"], json!("revision-calidad"));
    assert_eq!(recibo(&c)["motivo"], json!("faltó evidencia"));
    assert_eq!(hecho.fila["causa"], json!("revision-calidad"));
    assert!(hecho.marcar.is_none(), "{:?}", hecho.marcar);
    assert_eq!(
        std::fs::read(c.gestion.join("epic-x/STATUS.md")).unwrap(),
        antes
    );
}

/// A `devuelve` without a closed cause is refused, even with motive.
#[test]
fn devuelve_without_a_closed_cause_is_refused() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    let e = como(&c, PM, "devuelve", "faltó evidencia", "").unwrap_err();
    assert!(e.contains("--causa"), "{e}");
    let e = como(&c, PM, "devuelve", "faltó evidencia", "no-existe").unwrap_err();
    assert!(e.contains("--causa"), "{e}");
    assert!(recibo(&c).get("revision").is_none());
}

/// Seeds `T-1` to `EnColaMerge` through the single writer: receipt steps to
/// the open PR, then the typed signature and queue events.
fn en_cola_de_merge(c: &Caso) {
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::{PedidoId, Sha};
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
    let pedido = PedidoId::nuevo("T-1").unwrap();
    let actor = Actor::nuevo("po").unwrap();
    let en = Instante::nuevo("2026-12-08T00:00:01Z").unwrap();
    for evento in [
        Evento::Approved {
            pedido: pedido.clone(),
            head: Sha::nuevo(PR_HEAD).unwrap(),
            source: relay_core::evento::ApprovalSource::Pm,
            actor: actor.clone(),
            en: en.clone(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::EncoladaMerge {
            pedido: pedido.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
    ] {
        let n: i64 = base
            .query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0))
            .unwrap();
        relay_log::registrar(&mut base, &evento, &format!("test#{n}"), None).unwrap();
    }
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
    let pid = relay_core::ids::PedidoId::nuevo("T-1").unwrap();
    relay_log::proyeccion::leer(&base, &pid)
        .unwrap()
        .expect("projection")
        .estado()
        .nombre()
        .to_string()
}

/// A request in `EnColaMerge`: after `revisar <id> devuelve --motivo m
/// --causa revision-calidad` its projection is `Devuelto` and the log holds
/// one `Devuelto` event with motivo `m` (and no manual recipe); the closed
/// causa rides on the receipt top level and on the row.
#[test]
fn devuelve_registra_el_evento_y_mueve_a_devuelto() {
    let c = caso(Some(
        json!({"id": "T-1", "ticket": "T", "branch": "dev/T", "base": COMMIT,
               "intento": "I-1", "session": "ses-1",
               "status": "delivered", "commit": COMMIT, "por": "dev-x"}),
    ));
    en_cola_de_merge(&c);
    assert_eq!(estado(&c), "EnColaMerge");
    let hecho = como(&c, PM, "devuelve", "m", "revision-calidad").unwrap();
    assert!(hecho.marcar.is_none(), "{:?}", hecho.marcar);
    assert_eq!(hecho.fila["veredicto"], "devuelve");
    assert_eq!(recibo(&c)["revision"]["motivo"], "m");
    assert_eq!(recibo(&c)["revision"]["causa"], "revision-calidad");
    assert_eq!(recibo(&c)["motivo"], "m");
    assert_eq!(recibo(&c)["causa"], "revision-calidad");
    assert_eq!(hecho.fila["causa"], "revision-calidad");
    assert_eq!(estado(&c), "Devuelto");
    assert_eq!(
        tipos(&c),
        [
            "Lanzado",
            "Arrancado",
            "Entregado",
            "ARevision",
            "PrAbierta",
            "Approved",
            "EncoladaMerge",
            "Devuelto"
        ]
    );
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let datos: String = base
        .query_row(
            "SELECT datos FROM eventos WHERE pedido = 'T-1' AND tipo = 'Devuelto'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    let datos: Value = serde_json::from_str(&datos).unwrap();
    assert_eq!(datos["Devuelto"]["motivo"], "m");
    assert_eq!(datos["Devuelto"]["actor"], PM);
}

/// An invalid transition for the current state fails and writes nothing:
/// no event, no receipt revision, same projection.
#[test]
fn devuelve_en_estado_invalido_no_escribe_nada() {
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::PedidoId;
    let c = caso(Some(
        json!({"id": "T-1", "ticket": "T", "branch": "dev/T", "base": COMMIT,
               "intento": "I-1", "session": "ses-1",
               "status": "delivered", "commit": COMMIT, "por": "dev-x"}),
    ));
    en_cola_de_merge(&c);
    let ruta = relay_log::ruta_db(&c.root);
    let mut base = relay_log::conectar(&ruta).unwrap();
    let n: i64 = base
        .query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0))
        .unwrap();
    relay_log::registrar(
        &mut base,
        &Evento::Mergeada {
            pedido: PedidoId::nuevo("T-1").unwrap(),
            actor: Actor::nuevo("po").unwrap(),
            en: Instante::nuevo("2026-12-08T00:00:02Z").unwrap(),
            nota: None,
        },
        &format!("test#{n}"),
        None,
    )
    .unwrap();
    assert_eq!(estado(&c), "Mergeado");
    let antes_tipos = tipos(&c);
    let antes_fila = std::fs::read(c.root.join(".lanzar/T-1.delivery")).unwrap();
    let e = como(&c, PM, "devuelve", "m", "revision-calidad").unwrap_err();
    assert!(e.contains("transicion invalida"), "{e}");
    assert_eq!(tipos(&c), antes_tipos);
    assert_eq!(estado(&c), "Mergeado");
    assert_eq!(
        std::fs::read(c.root.join(".lanzar/T-1.delivery")).unwrap(),
        antes_fila
    );
    assert!(recibo(&c).get("revision").is_none());
}

/// Was `test_revisar_ok_dispara_el_merge...` and the PR-head pins: `ok`
/// retries the merge without passing the dev's commit, so the registered
/// head (another sha) is judged instead of the merge being dropped.
#[test]
fn ok_retries_the_merge_over_the_registered_head_not_the_dev_commit() {
    let c = caso(Some(json!({"id": "T-1", "commit": COMMIT, "pr": 7,
                              "pr_head": PR_HEAD, "status": "delivered"})));
    let hecho = como(&c, PM, "ok", "", "").unwrap();
    assert!(hecho.marcar.is_none());
    assert_eq!(hecho.fila["veredicto"], "ok");
    assert_eq!(hecho.fila["pr"], 7);
    assert_eq!(
        hecho.fila["merge_auto"], "drenador-despertado",
        "{}",
        hecho.fila
    );
    let hechos = drenar(&c);
    assert!(
        matches!(
            hechos.as_slice(),
            [(7, Veredicto::Procede(Resultado::Pendiente(_)))]
        ),
        "{hechos:?}"
    );
    assert!(
        drenar(&c).is_empty(),
        "the cursor makes the sweep once per fact"
    );
    assert_eq!(recibo(&c)["revision"]["commit"], COMMIT);
}

/// Without a PR there is nothing to merge: the verdict alone is written.
#[test]
fn ok_without_a_pr_only_writes_the_verdict() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    let hecho = como(&c, PM, "ok", "", "").unwrap();
    assert!(hecho.fila.get("merge_auto").is_none(), "{}", hecho.fila);
    assert_eq!(recibo(&c)["revision"]["veredicto"], "ok");
}

/// REVISION-PM-EXIGIDA (e): `revisar ok` leaves its own event in the log
/// (pedido, head, revisor), and a later `devuelve` supersedes it.
#[test]
fn ok_registra_su_evento_de_revision_y_un_devuelve_lo_supersede() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    como(&c, PM, "ok", "", "").unwrap();
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let filas = relay_log::consultas::revisiones_pm_de(&base, "T-1");
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].head, COMMIT);
    assert_eq!(filas[0].por, PM);
    drop(base);
    como(&c, PM, "devuelve", "faltó evidencia", "revision-calidad").unwrap();
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    assert!(
        relay_log::consultas::revisiones_pm_de(&base, "T-1").is_empty(),
        "an ok a return superseded is not live"
    );
}

/// EVENTO-APROBADA (b): `revisar ok` is one `Approved{pm}` on the reviewed
/// head and nothing else: no `RevisionPm`, no second event.
#[test]
fn ok_records_exactly_one_pm_approval() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    como(&c, PM, "ok", "", "").unwrap();
    let todos = tipos(&c);
    assert_eq!(
        todos.last().map(String::as_str),
        Some("Approved"),
        "{todos:?}"
    );
    assert_eq!(todos.iter().filter(|t| *t == "Approved").count(), 1);
    assert!(!todos.iter().any(|t| t == "RevisionPm" || t == "Firmada"));
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let datos: String = base
        .query_row(
            "SELECT datos FROM eventos WHERE pedido = 'T-1' AND tipo = 'Approved'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    let datos: Value = serde_json::from_str(&datos).unwrap();
    assert_eq!(datos["Approved"]["source"], "pm");
    assert_eq!(datos["Approved"]["head"], COMMIT);
    assert_eq!(datos["Approved"]["actor"], PM);
}

/// The dev and a foreign PM cannot judge; no receipt, no review.
#[test]
fn only_the_owner_pm_or_the_po_reviews_a_delivered_receipt() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    assert!(como(&c, "dev-T", "ok", "", "").is_err());
    assert!(como(&c, "PM-otro", "ok", "", "").is_err());
    assert!(como(&c, "claude", "ok", "", "").is_ok());
    assert!(recibo(&c).get("revision").is_some());
    let sin = caso(None);
    let e = como(&sin, PM, "ok", "", "").unwrap_err();
    assert!(e.contains("sin entrega registrada"), "{e}");
    let e = como(&c, PM, "devuelve", "", "").unwrap_err();
    assert!(!e.is_empty());
}

/// MERGE-MOTIVO-PERDIDO: `ok` over a PR whose precheck rejects reports the
/// literal motive in `merge_auto` instead of a bare `merge-rechazado`.
#[test]
fn ok_with_a_rejecting_precheck_reports_the_motive() {
    let d = tempfile::TempDir::new().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
    let main = fixture::init(&project, "a.txt", "uno\n").unwrap();
    GitCli
        .correr(&project, &["update-ref", "refs/remotes/origin/main", &main])
        .unwrap();
    // Production delta plus a test named with an incident id: rule 1 stays
    // out (the diff touches a module), rule 2 fires.
    // Same as merge_auto: incident id built at runtime, never a literal.
    let id = format!("m{}", 1447);
    std::fs::create_dir_all(project.join("tests")).unwrap();
    std::fs::write(
        project.join(format!("tests/test_{id}.py")),
        format!("def test_{id}_rechazo():\n    assert True\n"),
    )
    .unwrap();
    let head = fixture::cometer(&project, "a.txt", "dos\n", "pr").unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = '{}'\nui = false\n", gestion.display()),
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
        json!({"id": "T-1", "commit": COMMIT, "pr": 7, "pr_head": head,
               "status": "delivered", "project": project})
        .to_string(),
    )
    .unwrap();
    std::fs::write(gestion.join("epic-x/STATUS.md"), "| T-1 | reported |\n").unwrap();
    std::fs::write(
        gestion.join(".sesiones/aprobaciones.jsonl"),
        format!("{}\n", json!({"pr": 7, "sha": head, "por": "tecnica"})),
    )
    .unwrap();
    let c = Caso {
        _d: d,
        root,
        gestion,
    };
    como(&c, PM, "ok", "", "").unwrap();
    let hechos = drenar(&c);
    let [(7, Veredicto::Procede(Resultado::Rechazado(motivo)))] = hechos.as_slice() else {
        panic!("{hechos:?}");
    };
    assert!(motivo.contains("test-types rule 2 (D-334)"), "{motivo}");
}

/// FLUJO-COLA-AL-MOTOR: a PR whose head already has a live queue row is
/// decided; the sweep leaves it alone (a new enqueue replaces the owner and
/// would kill the running gate).
#[test]
fn the_sweep_skips_a_pr_with_a_live_row_at_its_head() {
    let c = caso(Some(json!({"id": "T-1", "commit": COMMIT, "pr": 7,
                              "pr_head": PR_HEAD, "status": "delivered"})));
    let viva: relay_gate::cola::Entrada = serde_json::from_value(json!({
        "id": "G-1", "seq": 1, "proyecto": "app", "sha": PR_HEAD, "head": PR_HEAD,
        "pr": 7, "tipo": "merge", "etapa": "merge", "estado": "corriendo",
        "encolado_ts": 1_700_000_000.0, "reintentos": 0,
    }))
    .unwrap();
    relay_gate::cola_io::escribir(&c.gestion, &[viva]).unwrap();
    como(&c, PM, "ok", "", "").unwrap();
    assert!(drenar(&c).is_empty());
}

/// DEVUELVE-AVISA-PM: the PO returns a request owned by `PM-x`; the owning PM
/// gets one notice carrying the ticket, the request, the PR, the head, the
/// cause and the literal motive.
#[test]
fn a_return_by_the_po_notifies_the_owning_pm_with_the_motive_and_cause() {
    let c = caso(Some(
        json!({"id": "T-1", "ticket": "T", "commit": COMMIT, "pr": 7,
                              "pr_head": PR_HEAD, "status": "delivered"}),
    ));
    como(
        &c,
        "claude",
        "devuelve",
        "faltó evidencia",
        "revision-calidad",
    )
    .unwrap();
    let mensajes = Mailbox::new(&c.root, PM).unwrap().messages().unwrap();
    assert_eq!(mensajes.len(), 1, "{mensajes:?}");
    let texto = &mensajes[0].text;
    assert!(texto.starts_with("[encargo] T:"), "{texto}");
    for esperado in [
        "T-1",
        "PR #7",
        PR_HEAD,
        "revision-calidad",
        "faltó evidencia",
    ] {
        assert!(texto.contains(esperado), "{esperado} missing in {texto}");
    }
}

/// DEVUELVE-AVISA-PM: a PM returning its own request already knows: no notice.
#[test]
fn a_pm_returning_its_own_request_sends_no_notice() {
    let c = caso(Some(
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    ));
    como(&c, PM, "devuelve", "faltó evidencia", "revision-calidad").unwrap();
    let mensajes = Mailbox::new(&c.root, PM).unwrap().messages().unwrap();
    assert!(mensajes.is_empty(), "{mensajes:?}");
}
