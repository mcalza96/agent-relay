//! ESTADO-ESCALADO: `relay resolve ... approve` records the supervisor's
//! `Approved` and hands the order to the one merge point: the gate row is
//! queued (never an `EnColaMerge` without one), or the refusal is reported.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::git as fixture;
use relay_engine_entrega::resolve::resolver;
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
    gestion: PathBuf,
    project: PathBuf,
    head: String,
}

fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    let main = fixture::init(
        &project,
        ".agent-relay/proyecto.toml",
        &format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    fixture::run(&project, &["update-ref", "refs/remotes/origin/main", &main]);
    let head = fixture::commit_file(&project, "a.txt", "dos\n", "pr").unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": "T-1", "ticket": "T", "project": project, "pm": "claude"})
        ),
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/T-1.delivery"),
        json!({"id": "T-1", "ticket": "T", "branch": "dev/T", "base": main,
               "intento": "I-1", "session": "ses-1", "status": "delivered",
               "commit": COMMIT, "pr": 7, "pr_head": head, "project": project})
        .to_string(),
    )
    .unwrap();
    Caso {
        _d: d,
        root,
        gestion,
        project,
        head,
    }
}

fn pid() -> relay_core::ids::PedidoId {
    relay_core::ids::PedidoId::nuevo("T-1").unwrap()
}

fn escribir_recibo(c: &Caso, propio: bool) {
    let mut doc = json!({"id": "T-1", "ticket": "T", "branch": "dev/T", "base": COMMIT,
                     "intento": "I-1", "session": "ses-1", "status": "delivered",
                     "commit": COMMIT, "por": "dev-x", "pr": 7,
                     "pr_head": c.head, "project": c.project});
    if propio {
        doc["propio"] = json!(true);
    }
    crate::recibo_tipado::escribir(&c.root, &doc);
}

fn estacionar(c: &Caso) {
    use relay_core::estado::EscalationClass;
    use relay_core::evento::{Actor, Evento, Instante};
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_log::registrar(
        &mut base,
        &Evento::Escalated {
            pedido: pid(),
            class: EscalationClass::ReworkNotConverging,
            detail: "no converge".into(),
            actor: Actor::nuevo("po").unwrap(),
            en: Instante::nuevo("2026-12-20T00:00:01Z").unwrap(),
        },
        relay_log::Origen::numerado("test"),
        None,
    )
    .unwrap();
}

/// Drives `T-1` to `Escalated` through the single writer: the receipt
/// registers the open PR, then the supervisor's park.
fn escalado(c: &Caso) {
    escribir_recibo(c, false);
    estacionar(c);
}

/// The PO's own order parked at `Escalated`: a PR with no dev behind it.
fn escalado_propio(c: &Caso) {
    escribir_recibo(c, true);
    estacionar(c);
}

fn registrar(c: &Caso, evento: &relay_core::evento::Evento) {
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_log::registrar(&mut base, evento, relay_log::Origen::numerado("test"), None).unwrap();
}

/// `T-1` parked at `Escalated` after three attempts fell without delivering
/// (each `merge_red` return from `Trabajando` liquidates its attempt Fallo).
fn escalado_con_tres_fallos(c: &Caso) {
    use relay_core::estado::EscalationClass;
    use relay_core::evento::{Actor, Evento, Instante, ReturnCause};
    use relay_core::ids::{IntentoId, SesionId, Sha};
    escribir_recibo(c, false);
    let actor = || Actor::nuevo("po").unwrap();
    let en = || Instante::nuevo("2026-12-20T00:00:01Z").unwrap();
    registrar(
        c,
        &Evento::Devuelto {
            pedido: pid(),
            motivo: "rev".to_string(),
            actor: actor(),
            en: en(),
            cause: Some(ReturnCause::Review),
        },
    );
    for intento in ["I-2", "I-3", "I-4"] {
        registrar(
            c,
            &Evento::Reintentado {
                pedido: pid(),
                intento: IntentoId::nuevo(intento).unwrap(),
                base: Sha::nuevo(COMMIT).unwrap(),
                actor: actor(),
                en: en(),
            },
        );
        registrar(
            c,
            &Evento::Arrancado {
                pedido: pid(),
                intento: IntentoId::nuevo(intento).unwrap(),
                sesion: SesionId::nuevo(format!("ses-{intento}")).unwrap(),
                actor: actor(),
                en: en(),
            },
        );
        registrar(
            c,
            &Evento::Devuelto {
                pedido: pid(),
                motivo: "rojo del gate de entrega".to_string(),
                actor: actor(),
                en: en(),
                cause: Some(ReturnCause::MergeRed),
            },
        );
    }
    registrar(
        c,
        &Evento::Escalated {
            pedido: pid(),
            class: EscalationClass::ReworkNotConverging,
            detail: "tres fallos".to_string(),
            actor: actor(),
            en: en(),
        },
    );
}

fn tipos_eventos(c: &Caso) -> Vec<String> {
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

fn devolver(c: &Caso, motivo: &str) -> Result<Value, String> {
    resolver(
        &c.root,
        "T-1",
        "return",
        Some(motivo),
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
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

fn filas_merge(c: &Caso) -> Vec<relay_gate::cola::Entrada> {
    relay_gate::cola_io::leer(&c.gestion)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.tipo == "merge")
        .collect()
}

/// D7: `resolve approve` leaves a gate row, not an `EnColaMerge` ghost.
#[test]
fn resolve_approve_encola_por_el_punto_unico_y_deja_fila_de_gate() {
    let c = caso();
    escalado(&c);
    assert_eq!(estado(&c), "Escalated");
    let salida = resolver(
        &c.root,
        "T-1",
        "approve",
        None,
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap();
    assert_eq!(salida["merge"]["estado"], "merge-encolado", "{salida}");
    assert_eq!(estado(&c), "EnColaMerge");
    let filas = filas_merge(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].head.as_deref(), Some(c.head.as_str()));
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let datos: String = base
        .query_row(
            "SELECT datos FROM eventos WHERE pedido = 'T-1' AND tipo = 'Approved'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    let datos: Value = serde_json::from_str(&datos).unwrap();
    assert_eq!(datos["Approved"]["source"], "supervisor");
    assert_eq!(datos["Approved"]["head"], json!(c.head));
}

/// Every resolve writes its own origin: an earlier resolve (any order) never
/// makes the next one fail on `eventos.origen` UNIQUE (2026-12-21, #2230 and
/// #2231 could not be resolved because one resolve existed already).
#[test]
fn un_resolve_previo_no_bloquea_el_siguiente() {
    let c = caso();
    escalado(&c);
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    base.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES ('OTRO-1', NULL, 'Nota', '{}', 'supervisor', '2026-12-20T00:00:00Z', 'resolve')",
        [],
    )
    .unwrap();
    drop(base);
    resolver(
        &c.root,
        "T-1",
        "discard",
        Some("ya no se integra"),
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap();
    assert_eq!(estado(&c), "Descartado");
    // CAUSAS-Y-DESCARTE: the discard is terminal for the PR too; the close
    // waits in the outbox for the engine to run it.
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let cierres: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM outbox WHERE destinatario = 'cerrar-pr' AND entregado_ts IS NULL",
            [],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(cierres, 1);
}

/// `resolve return` reports the rework it launched: `rework.relanzado` with
/// the new attempt, the order queued and the supervisor's motive in the
/// prompt.
#[test]
fn resolve_return_relanzado_reporta_el_rework_y_deja_el_lanzamiento_encolado() {
    let c = caso();
    escalado(&c);
    let salida = devolver(&c, "corrige la invariante I1").unwrap();
    assert_eq!(salida["accion"], "return", "{salida}");
    assert_eq!(salida["estado"], "Encolado", "{salida}");
    assert_eq!(salida["rework"]["resultado"], "relanzado", "{salida}");
    assert_eq!(salida["rework"]["intento"], "I-2", "{salida}");
    assert_eq!(estado(&c), "Encolado");
    assert!(tipos_eventos(&c).contains(&"Reintentado".to_string()));
    let prompt = salida["rework"]["prompt"].as_str().expect("prompt");
    let texto = std::fs::read_to_string(prompt).unwrap();
    assert!(texto.contains("corrige la invariante I1"), "{texto}");
}

/// With three failed attempts a `resolve return` does not relaunch: the
/// result is an error carrying the row (the CLI prints it and exits
/// nonzero), with the reason and the manual relaunch command over `--retry`.
#[test]
fn resolve_return_con_tres_fallos_no_relanza_y_reporta_el_siguiente_comando() {
    let c = caso();
    escalado_con_tres_fallos(&c);
    assert_eq!(estado(&c), "Escalated");
    let err = devolver(&c, "una vez más").unwrap_err();
    let fila: Value = serde_json::from_str(&err).unwrap();
    assert_eq!(fila["pedido"], "T-1", "{err}");
    assert_eq!(fila["estado"], "Escalated", "{err}");
    assert_eq!(fila["rework"]["resultado"], "escalado", "{err}");
    assert!(
        fila["rework"]["motivo"]
            .as_str()
            .unwrap()
            .contains("cortacircuito"),
        "{err}"
    );
    // One copy only, inside `rework`: neither the motivo nor the command
    // is repeated at the top level (nor under a second name).
    assert!(fila.get("motivo").is_none(), "{err}");
    assert!(fila.get("accion_siguiente").is_none(), "{err}");
    assert!(fila.get("comando_siguiente").is_none(), "{err}");
    assert!(fila["rework"].get("accion_siguiente").is_none(), "{err}");
    let siguiente = fila["rework"]["comando_siguiente"].as_str().unwrap();
    assert!(siguiente.contains("relay inbox lanzar"), "{siguiente}");
    assert!(siguiente.contains("--prompt"), "{siguiente}");
    assert!(siguiente.contains("--causa"), "{siguiente}");
    assert!(
        siguiente.contains(&relay_log::revision_choice_syntax()),
        "{siguiente}"
    );
    assert!(siguiente.contains("--retry"), "{siguiente}");
    assert!(siguiente.contains(&c.head), "{siguiente}");
    // No launch beyond the three failed attempts' retries (I-2, I-3, I-4).
    assert_eq!(
        tipos_eventos(&c)
            .iter()
            .filter(|t| *t == "Reintentado")
            .count(),
        3
    );
    assert_eq!(estado(&c), "Escalated");
}

/// An own PR has no dev to relaunch: recording the return is not an error,
/// the row says so (`ignorado`/`propio`) and the exit stays 0.
#[test]
fn resolve_return_de_pedido_propio_no_relanza_y_sale_ok() {
    let c = caso();
    escalado_propio(&c);
    let salida = devolver(&c, "revisa tu propia PR").unwrap();
    assert_eq!(salida["rework"]["resultado"], "ignorado", "{salida}");
    assert_eq!(salida["rework"]["propio"], true, "{salida}");
    assert!(
        salida["rework"]["motivo"]
            .as_str()
            .unwrap()
            .contains("propio"),
        "{salida}"
    );
    assert_eq!(salida["estado"], "Devuelto", "{salida}");
    assert_eq!(estado(&c), "Devuelto");
    assert!(!tipos_eventos(&c).contains(&"Reintentado".to_string()));
}
