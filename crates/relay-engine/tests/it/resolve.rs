//! ESTADO-ESCALADO: `relay resolve ... approve` records the supervisor's
//! `Approved` and hands the order to the one merge point: the gate row is
//! queued (never an `EnColaMerge` without one), or the refusal is reported.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::git as fixture;
use relay_engine_base::firmante::{Adapter, Firmante};
use relay_engine_entrega::resolve::{resolver, Resolucion};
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
    resolver_como(c, "", "return", Some(motivo))
}

/// `relay resolve` over `T-1` from the mailbox `buzon`, in a process under
/// the harness whose session is `s1`.
fn resolver_como(
    c: &Caso,
    buzon: &str,
    accion: &str,
    motivo: Option<&str>,
) -> Result<Value, String> {
    let adapters = [Adapter {
        nombre: "claude".into(),
        variables_sesion: vec!["CLAUDE_CODE_SESSION_ID".into()],
        ejecutables: vec!["claude".into()],
    }];
    resolver(&Resolucion {
        pedido: "T-1",
        accion,
        motivo,
        buzon,
        firmante: &Firmante {
            root: &c.root,
            adapters: &adapters,
            propio: "opencode",
            sistema: &crate::aprobar::BajoClaude,
        },
        git: &GitCli,
        forja: &FakeGitHub::default(),
        relay: Path::new("/no/existe/bin/relay"),
    })
}

fn registrar_sesion(c: &Caso) {
    std::fs::write(
        c.root.join(".pm-sessions.json"),
        json!({"claude": {"harness": "claude", "id": "s1"}}).to_string(),
    )
    .unwrap();
}

/// Approves as the PO with its registered session.
fn aprobar(c: &Caso) -> Result<Value, String> {
    registrar_sesion(c);
    resolver_como(c, "claude", "approve", None)
}

/// Rewrites the receipt row of `T-1` as a relaunch leaves it.
fn recibo_relanzado(c: &Caso, cambios: Value) {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let texto: String = base
        .query_row("SELECT datos FROM recibos WHERE id = 'T-1'", [], |f| {
            f.get(0)
        })
        .unwrap();
    let mut doc: Value = serde_json::from_str(&texto).unwrap();
    for (clave, valor) in cambios.as_object().unwrap() {
        if valor.is_null() {
            doc.as_object_mut().unwrap().remove(clave);
        } else {
            doc[clave] = valor.clone();
        }
    }
    base.execute(
        "UPDATE recibos SET datos = ?1 WHERE id = 'T-1'",
        [doc.to_string()],
    )
    .unwrap();
}

fn sin_pr(c: &Caso) {
    recibo_relanzado(
        c,
        json!({"status": "lanzado", "pr": null, "pr_head": null, "commit": null}),
    );
}

fn aprobacion(c: &Caso) -> Value {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let datos: String = base
        .query_row(
            "SELECT datos FROM eventos WHERE pedido = 'T-1' AND tipo = 'Approved'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    serde_json::from_str::<Value>(&datos).unwrap()["Approved"].clone()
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
    let salida = aprobar(&c).unwrap();
    assert_eq!(salida["merge"]["estado"], "merge-encolado", "{salida}");
    assert_eq!(estado(&c), "EnColaMerge");
    let filas = filas_merge(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].head.as_deref(), Some(c.head.as_str()));
    let firma = aprobacion(&c);
    assert_eq!(firma["source"], "supervisor");
    assert_eq!(firma["head"], json!(c.head));
    assert_eq!(firma["actor"], "po");
    assert_eq!(firma["harness"], "claude");
    assert_eq!(firma["sesion"], "s1");
}

/// A relaunched order's receipt lost its PR: the `PrAbierta` still names it,
/// and the approval signs that head and queues that PR.
#[test]
fn approve_reads_the_pr_from_the_event_when_the_receipt_lost_it() {
    let c = caso();
    escalado(&c);
    sin_pr(&c);
    let salida = aprobar(&c).unwrap();
    assert_eq!(salida["merge"]["estado"], "merge-encolado", "{salida}");
    assert_eq!(aprobacion(&c)["head"], json!(c.head));
    let filas = filas_merge(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].pr, Some(7));
    assert_eq!(filas[0].head.as_deref(), Some(c.head.as_str()));
}

/// Two `PrAbierta` (a PR never changes number, its head does): the last one
/// wins over a receipt that names the first.
#[test]
fn approve_signs_the_last_registered_head_not_the_receipts() {
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::{NumeroPr, Sha};
    let c = caso();
    escribir_recibo(&c, false);
    let viejo = c.head.clone();
    let nuevo = fixture::commit_file(&c.project, "b.txt", "tres\n", "pr 2").unwrap();
    registrar(
        &c,
        &Evento::PrAbierta {
            pedido: pid(),
            pr: NumeroPr::nuevo(7).unwrap(),
            head: Sha::nuevo(nuevo.clone()).unwrap(),
            actor: Actor::nuevo("registrar-pr").unwrap(),
            en: Instante::nuevo("2026-12-20T00:00:00Z").unwrap(),
        },
    );
    estacionar(&c);
    recibo_relanzado(&c, json!({"pr": 7, "pr_head": viejo}));
    let salida = aprobar(&c).unwrap();
    assert_eq!(salida["merge"]["estado"], "merge-encolado", "{salida}");
    assert_eq!(
        (&salida["pr"], &salida["head"]),
        (&json!(7), &json!(nuevo)),
        "the row names what was approved"
    );
    assert_eq!(aprobacion(&c)["head"], json!(nuevo));
    let filas = filas_merge(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].pr, Some(7));
    assert_eq!(filas[0].head.as_deref(), Some(nuevo.as_str()));
}

/// Nobody approves without the role, without a registered session, or over a
/// PR that cannot be read: the order stays parked with no new event.
#[test]
fn a_refused_approve_writes_nothing() {
    let c = caso();
    escalado(&c);
    let antes = tipos_eventos(&c);
    let quieto = |e: &str| {
        assert_eq!(estado(&c), "Escalated", "{e}");
        assert_eq!(tipos_eventos(&c), antes, "{e}");
        assert!(filas_merge(&c).is_empty(), "{e}");
    };
    let e = resolver_como(&c, "claude", "approve", None).unwrap_err();
    assert!(e.contains("no registered session"), "{e}");
    quieto(&e);
    registrar_sesion(&c);
    for buzon in ["", "dev-x"] {
        let e = resolver_como(&c, buzon, "approve", None).unwrap_err();
        assert!(e.contains("AGENT_RELAY_BUZON (claude)"), "{e}");
        quieto(&e);
    }
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    base.execute(
        "UPDATE eventos SET datos = json_remove(datos, '$.PrAbierta.head')
         WHERE pedido = 'T-1' AND tipo = 'PrAbierta'",
        [],
    )
    .unwrap();
    let e = aprobar(&c).unwrap_err();
    assert!(e.contains("unreadable PrAbierta"), "{e}");
    quieto(&e);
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
    resolver_como(&c, "", "discard", Some("ya no se integra")).unwrap();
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
    sin_pr(&c);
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
