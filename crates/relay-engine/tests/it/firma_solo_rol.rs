//! FIRMA-SOLO-ROL (PO order M-3890, PR #1820 shape): `Firmada` requires
//! the signer's mailbox to hold the missing role. A PM mailbox holds no
//! signing role, so neither `aprobar` nor `revisar ok` may leave the pedido
//! signed (`Firmada`) or queue the merge while the role signature is
//! missing. The #1820 incident merged a PR whose diff touched no protected
//! zone on the PM's review alone, recording `Firmada` under the PM's name.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_engine::aprobar::{aprobar, Aprobacion};
use relay_engine::firmante::{Firmante, Sistema};
use relay_engine::revisar_aplicar::{revisar, Revision};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const PM: &str = "PM-calidad";
const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// No zone file: the #1820 shape (routine change outside every protected
/// zone, still pending the technical signature the flow requested).
const UNZONED_DIFF: &str = "scripts/atajo.sh";
/// A zone file: the technical signature is required and missing.
const ZONED_DIFF: &str = "crates/relay-engine/src/cambio.rs";

struct Nadie;

impl Sistema for Nadie {
    fn var(&self, _: &str) -> Option<String> {
        None
    }
    fn yo(&self) -> i64 {
        1
    }
    fn tabla(&self) -> Option<HashMap<String, (i64, String)>> {
        None
    }
    fn inicio(&self, _: i64) -> Option<String> {
        None
    }
}

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
    gestion: PathBuf,
    head: String,
}

fn git(repo: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// A delivered PR whose diff touches exactly `diff`: the production shape
/// (`ui = false`, both roles configured, zones declared). The event base is
/// seeded like production has one, so a stray `Firmada` would show.
fn caso(diff: &str) -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!(
            "gestion = \"{}\"\nui = false\nmerge_autoriza = [\"po\", \"tecnica\"]\n\
             [firma]\nzonas = [\"crates/relay-gate/**\", \"crates/relay-engine/**\", \
             \"crates/relay-core/**\", \".agent-relay/proyecto.toml\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    std::fs::write(project.join("base.txt"), "base\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let main = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
    let ruta = project.join(diff);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(&ruta, "cambio\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    // Production mapping: the PO holds `po`, `claude` holds `tecnica`.
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"PO\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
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
        json!({"id": "T-1", "ticket": "T", "commit": COMMIT, "pr": 7,
               "pr_head": head, "status": "delivered", "project": project})
        .to_string(),
    )
    .unwrap();
    let ruta_db = relay_log::ruta_db(&root);
    let mut base_db = relay_log::conectar(&ruta_db).unwrap();
    relay_log::importar(&mut base_db, &root).unwrap();
    Caso {
        _d: d,
        root,
        gestion,
        head,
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

fn cola(c: &Caso) -> Vec<relay_gate::cola::Entrada> {
    relay_gate::cola_io::leer(&c.gestion).unwrap_or_default()
}

fn aprobar_como(c: &Caso, buzon: &str, sha: &str) -> Result<Value, String> {
    let s = Nadie;
    let f = Firmante {
        root: &c.root,
        adapters: &[],
        propio: "opencode",
        sistema: &s,
    };
    aprobar(&Aprobacion {
        root: &c.root,
        pr: 7,
        sha,
        nota: None,
        candados_ok: None,
        sin_preview: false,
        buzon,
        firmante: &f,
        git: &GitCli,
        forja: &FalsoGitHub::default(),
        relay: Path::new("/no/existe/bin/relay"),
    })
}

fn revisar_ok(c: &Caso) -> relay_engine::revisar_aplicar::Hecho {
    revisar(&Revision {
        root: &c.root,
        id: "T-1",
        veredicto: "ok",
        motivo: "",
        causa: "",
        por: PM,
        git: &GitCli,
        forja: &FalsoGitHub::default(),
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap()
}

/// The PM holds no signing role: `aprobar` refuses before writing anything.
#[test]
fn pm_aprobar_leaves_no_firmada_while_tecnica_missing() {
    let c = caso(ZONED_DIFF);
    let head = c.head.clone();
    let e = aprobar_como(&c, PM, &head).unwrap_err();
    assert!(e.contains("sin identidad válida"), "{e}");
    assert!(
        !tipos(&c).contains(&"Firmada".to_string()),
        "{:?}",
        tipos(&c)
    );
    assert_eq!(estado(&c), "PrAbierta");
    assert!(cola(&c).is_empty());
}

/// A PM `revisar ok` on a PR pending the technical signature reports the
/// missing signature instead of queuing the merge.
#[test]
fn pm_revisar_ok_queues_nothing_while_tecnica_missing() {
    let c = caso(ZONED_DIFF);
    let hecho = revisar_ok(&c);
    assert_eq!(
        hecho.fila["merge_auto"],
        json!("merge-pendiente"),
        "{}",
        hecho.fila
    );
    assert!(
        !tipos(&c).contains(&"Firmada".to_string()),
        "{:?}",
        tipos(&c)
    );
    assert!(cola(&c).is_empty(), "{:?}", cola(&c));
    assert_eq!(estado(&c), "PrAbierta");
}

/// The #1820 shape: the diff touches no protected zone, but the technical
/// signature was requested and never arrived. The PM's review still leaves
/// the pedido unsigned and the merge unqueued.
#[test]
fn pm_revisar_ok_on_unzoned_diff_queues_nothing_while_tecnica_missing() {
    let c = caso(UNZONED_DIFF);
    let hecho = revisar_ok(&c);
    assert_eq!(
        hecho.fila["merge_auto"],
        json!("merge-pendiente"),
        "{}",
        hecho.fila
    );
    assert!(
        !tipos(&c).contains(&"Firmada".to_string()),
        "{:?}",
        tipos(&c)
    );
    assert!(cola(&c).is_empty(), "{:?}", cola(&c));
    assert_eq!(estado(&c), "PrAbierta");
}
