//! DEVUELVE-CANCELA-MERGE §3: the veto over the last typed event and the
//! one-shot `Devuelto` → `Mergeada` repair.
//!
//! 1. `EncoladaMerge` then `Devuelto` before the push withdraws the row
//!    without merging (`fila <id> retirada: pedido Devuelto por …`).
//! 2. A `Devuelto` order whose head is in main repairs to `Mergeada` with
//!    the repair note; without the head in main it stays `Devuelto` and no
//!    `Mergeada` is recorded.
//! 3. The same return during the first phase of a running gate stops it
//!    before the second, alone and in a batch; a failed read does not.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{PedidoId, Sha};
use relay_core::testkit::repo::{Builder, Repo};
use relay_engine_merge::merge_cadena::{
    fusionar, puerta_completa, ChainError, Fin, Mundo, Paso, Puerta, PuertaMerge,
};
use relay_engine_merge::merge_lote::{fusionar_lote, DestinoMiembro, Miembro, MundoLote};
use relay_engine_merge::merge_veto::{
    registrar_mergeada_tras_devolucion, veto_firme, veto_merge, veto_pedidos,
    NOTA_INTEGRADO_TRAS_DEVOLUCION,
};
use relay_git::arbol::GitCli;
use relay_git::fusion::VistaPr;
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

fn devolver(root: &Path, pedido: &str) {
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    relay_log::registrar(
        &mut base,
        &Evento::Devuelto {
            pedido: PedidoId::nuevo(pedido).unwrap(),
            motivo: "m".to_string(),
            actor: Actor::nuevo(PO).unwrap(),
            en: Instante::nuevo(T2).unwrap(),
            cause: None,
        },
        &format!("veto/{pedido}#devuelto"),
        None,
    )
    .unwrap();
}

const PASS: &str = r#"<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="a"/></testsuite>"#;

/// Orders `T-<n>` queued for merge as rows `G-<n>` of PR `n`, over a project
/// whose gate has two phases: the first leaves a green JUnit, the second
/// leaves the file `segunda`.
struct Cola {
    repo: Repo,
    out: tempfile::TempDir,
    main: String,
    heads: Vec<String>,
    /// The order returned while the first phase runs.
    devuelve: Option<&'static str>,
}

impl Cola {
    fn nueva(prs: u64, devuelve: Option<&'static str>) -> Self {
        let out = tempfile::tempdir().unwrap();
        let config = format!(
            "gate = [\"mkdir -p r && cp fx/pass.xml r/a.xml && echo 1 >> {}\", \"echo 2 >> {}\"]\n\
             junit = \"r/a.xml\"\n",
            relay_core::testkit::bin::shell_path(&out.path().join("primera")),
            relay_core::testkit::bin::shell_path(&out.path().join("segunda")),
        );
        let mut repo =
            Repo::with(Builder::new().config(&config).file("fx/pass.xml", PASS)).unwrap();
        relay_gate::arbol_generado::escribir_vigente(repo.app()).unwrap();
        let main = repo.commit("vigente").unwrap().trim().to_string();
        repo.git(&["push", "-q", "origin", "main"]).unwrap();
        let mut c = Self {
            repo,
            out,
            main,
            heads: Vec::new(),
            devuelve,
        };
        std::fs::create_dir_all(c.root()).unwrap();
        let mut filas = Vec::new();
        for n in 1..=prs {
            c.repo
                .git(&["checkout", "-q", "--detach", &c.main])
                .unwrap();
            c.repo.write(&format!("{n}.txt"), "x\n").unwrap();
            let head = c.repo.commit("pr").unwrap().trim().to_string();
            sembrar(&c.root(), &format!("T-{n}"), &head, false, c.repo.app());
            filas.push(
                serde_json::from_value(json!({
                    "id": format!("G-{n}"), "seq": n, "proyecto": "/p", "tipo": "merge",
                    "head": head, "pr": n, "estado": "corriendo", "encolado_ts": 1.0,
                    "request_id": format!("T-{n}"),
                }))
                .unwrap(),
            );
            c.heads.push(head);
        }
        relay_gate::cola_io::escribir(&c.gestion(), &filas).unwrap();
        c
    }

    fn gestion(&self) -> PathBuf {
        self.out.path().join("gestion")
    }

    fn root(&self) -> PathBuf {
        self.gestion().join("inbox")
    }

    fn corrio(&self, fase: &str) -> bool {
        self.out.path().join(fase).exists()
    }

    fn main_remoto(&self) -> String {
        let linea = self.repo.git(&["ls-remote", "origin", "refs/heads/main"]);
        linea.unwrap().split('\t').next().unwrap().to_string()
    }

    fn gate(&self, n: u64, fusion: &str, base: &str, vivos: &[(u64, &str)]) -> Puerta {
        let retirada = || {
            if let Some(pedido) = self.devuelve.filter(|_| self.corrio("primera")) {
                if estado(&self.root(), pedido) == "EnColaMerge" {
                    devolver(&self.root(), pedido);
                }
            }
            vivos
                .iter()
                .find_map(|(pr, fila)| veto_firme(&self.root(), &self.gestion(), *pr, fila))
        };
        let gate = PuertaMerge {
            project: self.repo.app(),
            gestion: &self.gestion(),
            tool: Path::new("/no/tool"),
            numero: n,
            ticket: None,
            candados_ok: None,
            lote: None,
            espera_s: 0.0,
            disco: relay_gate::tree::Disco::default(),
            retirada: &retirada,
        };
        puerta_completa(&gate, fusion, base, None)
    }

    fn sola(&self, n: u64) -> Result<Fin, ChainError> {
        let paso = Paso {
            project: self.repo.app(),
            gestion: &self.gestion(),
            numero: n,
            head: &self.heads[n as usize - 1],
            vista: &VistaPr::default(),
        };
        fusionar(&GitCli, &paso, self.main_remoto(), &Sola(self, n))
    }

    fn lote(&self) -> Result<Vec<DestinoMiembro>, String> {
        let vista = VistaPr::default();
        let filas: Vec<String> = (1..=self.heads.len()).map(|n| format!("G-{n}")).collect();
        let miembros: Vec<Miembro> = filas
            .iter()
            .zip(&self.heads)
            .zip(1..)
            .map(|((fila, head), numero)| Miembro {
                fila,
                numero,
                head,
                vista: &vista,
            })
            .collect();
        fusionar_lote(
            &GitCli,
            self.repo.app(),
            &self.gestion(),
            self.main_remoto(),
            &miembros,
            self,
        )
        .map(|s| s.miembros)
    }

    /// `(resultado, motivo)` of every gate run in the book.
    fn libro(&self) -> Vec<(String, String)> {
        relay_log::gate::rows_for(&self.gestion())
            .iter()
            .map(|f| {
                let campo = |k: &str| f.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                (campo("resultado"), campo("motivo"))
            })
            .collect()
    }
}

struct Sola<'a>(&'a Cola, u64);

impl Mundo for Sola<'_> {
    fn puerta(&self, fusion: &str, base: &str, _: Option<&str>) -> Puerta {
        let fila = format!("G-{}", self.1);
        self.0.gate(self.1, fusion, base, &[(self.1, &fila)])
    }
    fn head_actual(&self) -> Option<String> {
        None
    }
    fn veto(&self) -> Option<String> {
        self.0.veto_de(self.1, &format!("G-{}", self.1))
    }
    fn publicar(&self, _: serde_json::Value) {}
}

impl MundoLote for Cola {
    fn puerta(&self, n: u64, f: &str, base: &str, _: &str, vivos: &[(u64, &str)]) -> Puerta {
        self.gate(n, f, base, vivos)
    }
    fn head_actual(&self, _: u64) -> Option<String> {
        None
    }
    fn veto_de(&self, n: u64, fila: &str) -> Option<String> {
        veto_merge(&self.root(), &self.gestion(), n, Some(fila))
    }
    fn publicar(&self, _: &str, _: serde_json::Value) {}
}

/// The cut gate withdraws the row with the veto's own detail and leaves no
/// verdict: the same tree, asked for by a standing order, runs every phase.
#[test]
fn a_return_during_the_first_phase_stops_the_gate_before_the_second() {
    let mut c = Cola::nueva(1, Some("T-1"));
    let fin = c.sola(1);
    assert_eq!(
        fin,
        Err(ChainError::Replaced(format!(
            "fila G-1 retirada: pedido Devuelto por {PO} a las {T2}"
        )))
    );
    assert!(c.corrio("primera") && !c.corrio("segunda"));
    assert_eq!(c.main_remoto(), c.main);
    assert_eq!(c.libro(), [("tope".into(), "fila-retirada".into())]);

    let fusion = c.repo.git(&["rev-parse", &c.heads[0]]).unwrap();
    c.devuelve = None;
    let otra = c.gate(1, fusion.trim(), &c.main, &[]);
    assert_eq!(otra, Puerta::Verde);
    assert!(c.corrio("segunda"), "the cut run proved nothing");
}

#[test]
fn a_standing_order_runs_every_phase_and_merges() {
    let c = Cola::nueva(1, None);
    let Ok(Fin::Empujado(f)) = c.sola(1) else {
        panic!("a standing order merges")
    };
    assert!(c.corrio("segunda"));
    assert_eq!(c.main_remoto(), f);
}

/// Fn carries the returned PR, so finishing its gate proves nothing that
/// can be pushed: the batch ends and the other PR merges alone.
#[test]
fn a_return_inside_a_batch_ends_it_and_the_rest_merge_alone() {
    let c = Cola::nueva(2, Some("T-1"));
    let lote = c.lote();
    assert!(
        lote.as_ref()
            .is_err_and(|e| e.contains("fila G-1 retirada: pedido Devuelto")),
        "{lote:?}"
    );
    assert!(!c.corrio("segunda"));
    assert_eq!(c.main_remoto(), c.main);
    let sola = c.sola(2);
    assert!(matches!(sola, Ok(Fin::Empujado(_))), "{sola:?}");
}

/// A member withdrawn before the chain is not in Fn and does not end it.
#[test]
fn a_member_left_out_of_the_batch_does_not_stop_its_gate() {
    let c = Cola::nueva(2, None);
    devolver(&c.root(), "T-1");
    let lote = c.lote().unwrap();
    assert!(matches!(lote[0], DestinoMiembro::Retirado { .. }));
    assert!(matches!(lote[1], DestinoMiembro::Fusionado { .. }));
    assert!(c.corrio("segunda"));
}

/// A withdrawal founded on a failed read stops the push, never a running
/// gate.
#[test]
fn a_failed_read_does_not_stop_a_running_gate() {
    let c = Cola::nueva(1, None);
    let (root, gestion) = (c.root(), c.gestion());
    let veto = || {
        (
            veto_firme(&root, &gestion, 1, "G-1"),
            veto_merge(&root, &gestion, 1, Some("G-1")),
        )
    };
    let db = relay_log::ruta_db(&root);
    let base = rusqlite::Connection::open(&db).unwrap();
    base.execute_batch("ALTER TABLE eventos RENAME COLUMN actor TO otro;")
        .unwrap();
    drop(base);
    let (firme, final_) = veto();
    assert_eq!(firme, None);
    assert!(final_.is_some_and(|d| d.contains("sin último evento")));

    for resto in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{resto}", db.display()));
    }
    std::fs::write(&db, "not a database").unwrap();
    assert_eq!(veto().0, None);
}
