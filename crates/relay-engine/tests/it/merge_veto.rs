//! DEVUELVE-CANCELA-MERGE §3: the veto over the last typed event and the
//! one-shot `Devuelto` → `Mergeada` repair.
//!
//! 1. `EncoladaMerge` then `Devuelto` before the push withdraws the row
//!    without merging (`fila <id> retirada: pedido Devuelto por …`).
//! 2. A `Devuelto` order whose head is in main repairs to `Mergeada` with
//!    the repair note; without the head in main it stays `Devuelto` and no
//!    `Mergeada` is recorded.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{PedidoId, Sha};
use relay_core::testkit::repo::Repo;
use relay_engine_merge::merge_veto::{
    registrar_mergeada_tras_devolucion, veto_pedidos, NOTA_INTEGRADO_TRAS_DEVOLUCION,
};
use relay_git::arbol::GitCli;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

const T1: &str = "2026-12-08T00:00:01Z";
const T2: &str = "2026-12-08T00:00:02Z";
const PO: &str = "po";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Caso {
    _repo: Repo,
    root: PathBuf,
    project: PathBuf,
}

/// Inbox (`gestion/inbox`) plus a git `project` whose `origin/main` the
/// test moves with `update-ref`, so `en_main` answers deterministically.
fn caso() -> Caso {
    let repo = Repo::new().unwrap();
    let project = repo.app().to_path_buf();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    repo.write(
        ".agent-relay/proyecto.toml",
        &format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    Caso {
        _repo: repo,
        root,
        project,
    }
}

/// Seeds `pedido` to `EnColaMerge` through the single writer, then records
/// `Devuelto` when `devuelto` is set. Returns the head the order was signed
/// with (a real commit of `project`).
fn sembrar(root: &Path, pedido: &str, head: &str, devuelto: bool, proyecto: &Path) {
    let ruta = relay_log::ruta_db(root);
    let mut base = relay_log::conectar(&ruta).unwrap();
    let id = PedidoId::nuevo(pedido).unwrap();
    for (k, status) in ["pending", "lanzado", "delivered", "verified", "registrado"]
        .iter()
        .enumerate()
    {
        let mut datos = json!({"id": pedido, "ticket": "T", "branch": "dev/T",
                               "base": head, "intento": "I-1", "session": "ses-1",
                               "status": status, "commit": head, "por": "dev-x",
                               "project": proyecto.to_string_lossy()});
        if *status == "registrado" {
            datos["pr"] = json!(7);
            datos["pr_head"] = json!(head);
        }
        relay_log::registrar_recibo(
            &mut base,
            root,
            &id,
            &datos,
            "2026-12-08T00:00:00Z",
            "dev-x",
            &format!("{pedido}#{k}"),
        )
        .unwrap();
    }
    let actor = Actor::nuevo(PO).unwrap();
    let en = Instante::nuevo(T1).unwrap();
    let mut eventos = vec![
        Evento::Firmada {
            pedido: id.clone(),
            head: Sha::nuevo(head).unwrap(),
            actor: actor.clone(),
            en: en.clone(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::EncoladaMerge {
            pedido: id.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
    ];
    if devuelto {
        eventos.push(Evento::Devuelto {
            pedido: id.clone(),
            motivo: "m".to_string(),
            actor: actor.clone(),
            en: Instante::nuevo(T2).unwrap(),
            cause: None,
        });
    }
    for evento in eventos {
        let n: i64 = base
            .query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0))
            .unwrap();
        relay_log::registrar(&mut base, &evento, &format!("{pedido}ev#{n}"), None).unwrap();
    }
}

fn tipos(root: &Path, pedido: &str) -> Vec<String> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let mut consulta = base
        .prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id")
        .unwrap();
    consulta
        .query_map([pedido], |f| f.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn estado(root: &Path, pedido: &str) -> String {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let pid = PedidoId::nuevo(pedido).unwrap();
    relay_log::proyeccion::leer(&base, &pid)
        .unwrap()
        .expect("projection")
        .estado()
        .nombre()
        .to_string()
}

#[test]
fn un_hecho_de_lente_no_retira_el_merge_encolado() {
    let c = caso();
    let head = git(&c.project, &["rev-parse", "HEAD"]);
    sembrar(&c.root, "T-1", &head, false, &c.project);
    let ruta = relay_log::ruta_db(&c.root);
    let mut base = relay_log::conectar(&ruta).unwrap();
    relay_log::registrar(
        &mut base,
        &Evento::Revisado {
            pedido: PedidoId::nuevo("T-1").unwrap(),
            head: Sha::nuevo(head.as_str()).unwrap(),
            lente: "inverso".to_string(),
            veredicto: "ok".to_string(),
            n_hallazgos: 0,
            actor: Actor::nuevo("revisor").unwrap(),
            en: Instante::nuevo(T2).unwrap(),
            confidence: None,
            n_blocking: 0,
        },
        "veto/T-1#revisado",
        None,
    )
    .unwrap();
    drop(base);
    assert_eq!(
        estado(&c.root, "T-1"),
        "EnColaMerge",
        "una lente no mueve el pedido"
    );
    assert_eq!(
        veto_pedidos(&c.root, &["T-1".to_string()], "G-1"),
        None,
        "un hecho de lente después de EncoladaMerge no retira la fila"
    );
}

/// `EncoladaMerge` + `Devuelto` before the push withdraws the row without
/// merging; while the last event is `EncoladaMerge` there is no veto.
#[test]
fn devuelto_antes_del_push_retira_la_fila_sin_fusionar() {
    let c = caso();
    let head = git(&c.project, &["rev-parse", "HEAD"]);
    sembrar(&c.root, "T-1", &head, false, &c.project);
    assert_eq!(
        veto_pedidos(&c.root, &["T-1".to_string()], "G-1"),
        None,
        "last event EncoladaMerge: no veto"
    );
    let ruta = relay_log::ruta_db(&c.root);
    let mut base = relay_log::conectar(&ruta).unwrap();
    relay_log::registrar(
        &mut base,
        &Evento::Devuelto {
            pedido: PedidoId::nuevo("T-1").unwrap(),
            motivo: "m".to_string(),
            actor: Actor::nuevo(PO).unwrap(),
            en: Instante::nuevo(T2).unwrap(),
            cause: None,
        },
        "veto/T-1#devuelto",
        None,
    )
    .unwrap();
    drop(base);
    assert_eq!(estado(&c.root, "T-1"), "Devuelto");
    assert_eq!(
        veto_pedidos(&c.root, &["T-1".to_string()], "G-1"),
        Some(format!(
            "fila G-1 retirada: pedido Devuelto por {PO} a las {T2}"
        )),
    );
}

/// A `Devuelto` order whose head is in main repairs to `Mergeada` with the
/// repair note; without the head in main it stays `Devuelto`.
#[test]
fn devuelto_con_head_en_main_se_repara_y_sin_head_no() {
    let c = caso();
    let dentro = git(&c.project, &["rev-parse", "HEAD"]);
    git(
        &c.project,
        &["update-ref", "refs/remotes/origin/main", &dentro],
    );
    sembrar(&c.root, "T-1", &dentro, true, &c.project);

    registrar_mergeada_tras_devolucion(
        &c.root,
        &GitCli,
        &c.project,
        "T-1",
        &dentro,
        PO,
        "2026-12-08T00:00:03Z",
    )
    .unwrap();
    assert_eq!(estado(&c.root, "T-1"), "Mergeado");
    let evento = tipos(&c.root, "T-1");
    assert_eq!(evento.last().map(String::as_str), Some("Mergeada"));
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let datos: String = base
        .query_row(
            "SELECT datos FROM eventos WHERE pedido = 'T-1' AND tipo = 'Mergeada'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    let datos: serde_json::Value = serde_json::from_str(&datos).unwrap();
    assert_eq!(datos["Mergeada"]["nota"], NOTA_INTEGRADO_TRAS_DEVOLUCION);
    // The return stays in history: the measures keep counting it.
    assert!(tipos(&c.root, "T-1").contains(&"Devuelto".to_string()));

    // A head outside main is refused: still `Devuelto`, no `Mergeada`.
    git(
        &c.project,
        &["commit", "-q", "--allow-empty", "-m", "fuera"],
    );
    let fuera = git(&c.project, &["rev-parse", "HEAD"]);
    sembrar(&c.root, "T-2", &fuera, true, &c.project);
    let e = registrar_mergeada_tras_devolucion(
        &c.root,
        &GitCli,
        &c.project,
        "T-2",
        &fuera,
        PO,
        "2026-12-08T00:00:03Z",
    )
    .unwrap_err();
    assert!(e.contains("no está en main"), "{e}");
    assert_eq!(estado(&c.root, "T-2"), "Devuelto");
    assert!(
        !tipos(&c.root, "T-2").contains(&"Mergeada".to_string()),
        "no Mergeada without the head in main"
    );
}

/// `Mergeada` on a `Devuelto` order restates the receipt to `mergeado` in
/// the same transaction: the receipt stops reading `superseded`, the
/// derivation closes the ticket (head in main) and `lanzables` drops it.
#[test]
fn mergeada_tras_devolucion_cierra_el_recibo_y_saca_el_ticket_de_lanzables() {
    let c = caso();
    let dentro = git(&c.project, &["rev-parse", "HEAD"]);
    git(
        &c.project,
        &["update-ref", "refs/remotes/origin/main", &dentro],
    );
    let gestion = c.root.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(gestion.join("epic-test")).unwrap();
    std::fs::write(
        gestion.join("epic-test/STATUS.md"),
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | T | pm/linea-0 |  | pending |  |  |  |\n",
    )
    .unwrap();
    let memo = c.root.parent().unwrap().parent().unwrap().join("memo");
    std::fs::create_dir_all(&memo).unwrap();
    sembrar(&c.root, "T-1", &dentro, true, &c.project);
    // El flujo real (`revisar devuelve`) reexpresa el recibo a `superseded`
    // tras el evento; el fixture parte de ese estado real.
    {
        let ruta = relay_log::ruta_db(&c.root);
        let mut base = relay_log::conectar(&ruta).unwrap();
        let id = PedidoId::nuevo("T-1").unwrap();
        relay_log::registrar_recibo(
            &mut base,
            &c.root,
            &id,
            &json!({"status": "superseded", "motivo": "m"}),
            "2026-12-08T00:00:02Z",
            PO,
            "devuelve/T-1",
        )
        .unwrap();
    }

    let entrada = || relay_engine::proyeccion::Entrada {
        gestion: &gestion,
        casa: None,
        ahora_min: None,
        ahora_epoch: None,
        memo_dir: &memo,
        estados: None,
    };
    // Before the repair the receipt reads `superseded`: open derivation,
    // the ticket is still a launch candidate.
    let antes = relay_engine::proyeccion::leer(&entrada(), &relay_engine::proyeccion::CliDiffs);
    assert!(!antes.cerrados.contains("T"), "devuelto: T sigue abierto");
    assert!(
        relay_engine::lanzables::evaluar(&antes)
            .iter()
            .any(|f| f.ticket == "T"),
        "devuelto: T sigue lanzable"
    );

    registrar_mergeada_tras_devolucion(
        &c.root,
        &GitCli,
        &c.project,
        "T-1",
        &dentro,
        PO,
        "2026-12-08T00:00:03Z",
    )
    .unwrap();

    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let id = PedidoId::nuevo("T-1").unwrap();
    let recibo = relay_log::mostrar_recibo(&base, &c.root, &id)
        .unwrap()
        .expect("receipt row");
    assert_eq!(recibo["status"], "mergeado");
    drop(base);

    let despues = relay_engine::proyeccion::leer(&entrada(), &relay_engine::proyeccion::CliDiffs);
    assert!(
        despues.cerrados.contains("T"),
        "mergeado en main: T cerrado"
    );
    assert!(
        !relay_engine::lanzables::evaluar(&despues)
            .iter()
            .any(|f| f.ticket == "T"),
        "mergeado: T fuera de lanzables"
    );
}
