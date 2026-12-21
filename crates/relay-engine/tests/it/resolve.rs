//! ESTADO-ESCALADO: `relay resolve ... approve` records the supervisor's
//! `Approved` and hands the order to the one merge point: the gate row is
//! queued (never an `EnColaMerge` without one), or the refusal is reported.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::git as fixture;
use relay_engine::resolve::resolver;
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

/// Drives `T-1` to `Escalated` through the single writer: the receipt
/// registers the open PR, then the supervisor's park.
fn escalado(c: &Caso) {
    use relay_core::estado::EscalationClass;
    use relay_core::evento::{Actor, Evento, Instante};
    let doc = json!({"id": "T-1", "ticket": "T", "branch": "dev/T", "base": COMMIT,
                     "intento": "I-1", "session": "ses-1", "status": "delivered",
                     "commit": COMMIT, "por": "dev-x", "pr": 7,
                     "pr_head": c.head, "project": c.project});
    crate::recibo_tipado::escribir(&c.root, &doc);
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let n = relay_log::next_event_id(&base).unwrap();
    relay_log::registrar(
        &mut base,
        &Evento::Escalated {
            pedido: pid(),
            class: EscalationClass::ReworkNotConverging,
            detail: "no converge".into(),
            actor: Actor::nuevo("po").unwrap(),
            en: Instante::nuevo("2026-12-20T00:00:01Z").unwrap(),
        },
        &format!("test#{n}"),
        None,
    )
    .unwrap();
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
