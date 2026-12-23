//! `merge_cadena::puerta_completa` over a real repo and a real gate run:
//! infrastructure gives no verdict (the PR keeps its approval and its turn);
//! only what the PR's own tree causes returns it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::{Builder, Repo};
use relay_engine_merge::merge_cadena::{
    fusionar, puerta_completa, Fin, Mundo, Paso, Puerta, PuertaMerge,
};
use relay_engine_merge::merge_lote::{fusionar_lote, Miembro, MundoLote};
use relay_gate::delivery::Lote;
use relay_git::arbol::GitCli;
use relay_git::fusion::VistaPr;
use std::path::Path;

const PASS: &str = r#"<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="a"/></testsuite>"#;
const FAIL: &str = r#"<testsuite tests="1" failures="1" errors="0"><testcase classname="m" name="a"><failure message="x"/></testcase></testsuite>"#;

/// The gate runs `gate.sh`; a PR changes the script to change the outcome.
const CONFIG: &str = "gate = \"sh gate.sh\"\njunit = \"r/a.xml\"\n";
const GREEN: &str = "mkdir -p r && cp fx/pass.xml r/a.xml\n";
const RED: &str = "mkdir -p r && cp fx/fail.xml r/a.xml\n";

struct Case {
    repo: Repo,
    gestion: tempfile::TempDir,
    base: String,
    fusion: String,
}

/// `main` with `gate.sh` = `on_main`, and F: main plus a PR whose files are
/// `pr_files`.
fn case(on_main: &str, pr_files: &[(&str, &str)]) -> Case {
    let mut repo = Repo::with(
        Builder::new()
            .config(CONFIG)
            .file("fx/pass.xml", PASS)
            .file("fx/fail.xml", FAIL)
            .file("gate.sh", on_main),
    )
    .unwrap();
    relay_gate::arbol_generado::escribir_vigente(repo.app()).unwrap();
    let base = repo.commit("vigente").unwrap();
    repo.git(&["push", "-q", "origin", "main"]).unwrap();
    repo.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    repo.write("dev.txt", "d\n").unwrap();
    for (path, text) in pr_files {
        repo.write(path, text).unwrap();
    }
    repo.commit("dev").unwrap();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    repo.git(&["merge", "-q", "--no-ff", "-m", "F", "dev"])
        .unwrap();
    let fusion = repo.git(&["rev-parse", "HEAD"]).unwrap();
    Case {
        repo,
        gestion: tempfile::tempdir().unwrap(),
        base: base.trim().to_string(),
        fusion: fusion.trim().to_string(),
    }
}

fn judge(c: &Case) -> Puerta {
    let gate = PuertaMerge {
        project: c.repo.app(),
        gestion: c.gestion.path(),
        tool: Path::new("/no/tool"),
        numero: 7,
        ticket: None,
        candados_ok: None,
        lote: None,
        espera_s: 0.0,
        disco: relay_gate::tree::Disco::default(),
        retirada: &|| None,
    };
    puerta_completa(&gate, &c.fusion, &c.base, None)
}

fn judge_disco(c: &Case, disco: relay_gate::tree::Disco) -> Puerta {
    let gate = PuertaMerge {
        project: c.repo.app(),
        gestion: c.gestion.path(),
        tool: Path::new("/no/tool"),
        numero: 7,
        ticket: None,
        candados_ok: None,
        lote: None,
        espera_s: 0.0,
        disco,
        retirada: &|| None,
    };
    puerta_completa(&gate, &c.fusion, &c.base, None)
}

/// GATE-DISCO-SE-REINTENTA: with the disk injected below the floor the
/// merge gate never starts and says so typed; with space again the same
/// F runs and passes.
#[test]
fn low_disk_waits_typed_and_space_lets_it_run() {
    let c = case(GREEN, &[]);
    let frenada = judge_disco(
        &c,
        relay_gate::tree::Disco::Fija {
            libre_gb: 5.0,
            min_gb: 20.0,
        },
    );
    assert!(
        matches!(&frenada, Puerta::DiscoBajo { detalle, libre_gb, min_gb }
            if *libre_gb == 5.0 && *min_gb == 20.0 && detalle.contains("disco bajo")),
        "{frenada:?}"
    );
    let corrida = judge_disco(
        &c,
        relay_gate::tree::Disco::Fija {
            libre_gb: 100.0,
            min_gb: 20.0,
        },
    );
    assert_eq!(corrida, Puerta::Verde);
}

fn book_path(c: &Case) -> std::path::PathBuf {
    relay_log::ruta_db(&relay_core::inbox::resolve_inbox(c.gestion.path()))
}

/// The event store of the case, held by another writer until dropped.
fn lock_book(c: &Case) -> rusqlite::Connection {
    let path = book_path(c);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let holder = rusqlite::Connection::open(&path).unwrap();
    holder
        .execute_batch("CREATE TABLE held (x); BEGIN EXCLUSIVE; INSERT INTO held VALUES (1);")
        .unwrap();
    holder
}

/// G-4101: the suite passed and its row could not be written. That is not
/// green (nothing enters main) and not this PR's red (it is not returned).
#[test]
fn a_locked_event_store_gives_no_verdict() {
    let c = case(GREEN, &[]);
    let _holder = lock_book(&c);
    let gate = judge(&c);
    assert!(
        matches!(&gate, Puerta::Tope(d) if d.contains("locked")),
        "{gate:?}"
    );
}

/// The other side: a failing test stays this PR's red when its row cannot be
/// written (a directory where the store goes fails at once, without the wait
/// of a lock).
#[test]
fn a_failing_test_is_red_even_when_the_event_store_cannot_be_written() {
    let c = case(GREEN, &[("gate.sh", RED)]);
    std::fs::create_dir_all(book_path(&c)).unwrap();
    let gate = judge(&c);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
}

/// G-3453: the gate ended well and left no JUnit.
#[test]
fn missing_results_give_no_verdict() {
    let c = case(GREEN, &[("gate.sh", "exit 0\n")]);
    let gate = judge(&c);
    assert!(
        matches!(&gate, Puerta::Tope(d) if d.contains(relay_gate::cola_reintento::SIN_RESULTADOS)),
        "{gate:?}"
    );
}

/// Code that does not compile leaves no JUnit either, and is red.
#[test]
fn a_compile_failure_is_red() {
    let c = case(
        GREEN,
        &[(
            "gate.sh",
            "echo 'error[E0425]: cannot find value'; exit 101\n",
        )],
    );
    let gate = judge(&c);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
}

#[test]
fn a_failing_test_is_red_and_main_s_own_red_lets_the_pr_in() {
    let own = case(GREEN, &[("gate.sh", RED)]);
    let gate = judge(&own);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
    let inherited = case(RED, &[]);
    assert_eq!(judge(&inherited), Puerta::Verde);
}

/// A tree the gate refuses before any test is refused again every time: it
/// goes back to its author, never to the queue.
#[test]
fn a_refused_tree_is_red() {
    let gate_key = case(
        GREEN,
        &[(
            ".agent-relay/proyecto.toml",
            "gate = \"true\"\njunit = \"r/a.xml\"\n",
        )],
    );
    let gate = judge(&gate_key);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
    let unreadable = case(GREEN, &[(".agent-relay/proyecto.toml", "gate = [\n")]);
    let gate = judge(&unreadable);
    assert!(matches!(gate, Puerta::Rojo(_)), "{gate:?}");
}

/// PRs over one green `main`, judged by the real merge gate, in a batch
/// or alone.
struct Prs {
    repo: Repo,
    gestion: tempfile::TempDir,
    main: String,
    heads: Vec<String>,
}

impl Prs {
    /// PR `i + 1` writes `files[i]`.
    fn new(files: &[(&str, &str)]) -> Self {
        let Case {
            mut repo,
            gestion,
            base: main,
            ..
        } = case(GREEN, &[]);
        let heads = files
            .iter()
            .map(|(path, text)| {
                repo.git(&["checkout", "-q", "--detach", &main]).unwrap();
                repo.write(path, text).unwrap();
                repo.commit(path).unwrap().trim().to_string()
            })
            .collect();
        repo.git(&["checkout", "-q", "--detach", &main]).unwrap();
        Self {
            repo,
            gestion,
            main,
            heads,
        }
    }

    fn gate(&self, numero: u64, fusion: &str, base: &str, lote: Option<Lote>) -> Puerta {
        let gate = PuertaMerge {
            project: self.repo.app(),
            gestion: self.gestion.path(),
            tool: Path::new("/no/tool"),
            numero,
            ticket: None,
            candados_ok: None,
            lote,
            espera_s: 0.0,
            disco: relay_gate::tree::Disco::default(),
            retirada: &|| None,
        };
        puerta_completa(&gate, fusion, base, None)
    }

    fn remote_main(&self) -> String {
        let line = self.repo.git(&["ls-remote", "origin", "refs/heads/main"]);
        line.unwrap().split('\t').next().unwrap().to_string()
    }

    /// The batch of these PRs, from the main of now.
    fn batch(&self, numeros: &[u64]) -> Result<relay_engine_merge::merge_lote::SalidaLote, String> {
        let vista = VistaPr::default();
        let filas: Vec<String> = numeros.iter().map(|n| format!("G-{n}")).collect();
        let miembros: Vec<Miembro> = numeros
            .iter()
            .zip(&filas)
            .map(|(&numero, fila)| Miembro {
                fila,
                numero,
                head: &self.heads[numero as usize - 1],
                vista: &vista,
            })
            .collect();
        fusionar_lote(
            &GitCli,
            self.repo.app(),
            self.gestion.path(),
            self.remote_main(),
            &miembros,
            self,
        )
    }

    /// The single path of PR `numero` over the main of now.
    fn alone(&self, numero: u64) -> Fin {
        let paso = Paso {
            project: self.repo.app(),
            gestion: self.gestion.path(),
            numero,
            head: &self.heads[numero as usize - 1],
            vista: &VistaPr::default(),
        };
        let world = Alone(self, numero);
        fusionar(&GitCli, &paso, self.remote_main(), &world).unwrap()
    }
}

impl MundoLote for Prs {
    fn puerta(
        &self,
        numero: u64,
        fusion: &str,
        base: &str,
        origen: &str,
        _: &[(u64, &str)],
    ) -> Puerta {
        let lote = Lote {
            origen: origen.to_string(),
            sellos: std::collections::BTreeMap::new(),
        };
        self.gate(numero, fusion, base, Some(lote))
    }
    fn head_actual(&self, _: u64) -> Option<String> {
        None
    }
    fn veto_de(&self, _: u64, _: &str) -> Option<String> {
        None
    }
    fn publicar(&self, _: &str, _: serde_json::Value) {}
}

struct Alone<'a>(&'a Prs, u64);

impl Mundo for Alone<'_> {
    fn puerta(&self, fusion: &str, base: &str, _: Option<&str>) -> Puerta {
        self.0.gate(self.1, fusion, base, None)
    }
    fn head_actual(&self) -> Option<String> {
        None
    }
    fn veto(&self) -> Option<String> {
        None
    }
    fn publicar(&self, _: serde_json::Value) {}
}

/// A failing test in a batch of two charges nobody and moves nothing: each
/// PR then proves alone, the green one enters and the red one is returned.
#[test]
fn a_batch_with_a_failing_test_leaves_each_pr_to_the_single_path() {
    let prs = Prs::new(&[("one.txt", "1\n"), ("gate.sh", RED)]);
    let batch = prs.batch(&[1, 2]);
    assert!(batch.is_err(), "{batch:?}");
    assert_eq!(prs.remote_main(), prs.main);
    let Fin::Empujado(green) = prs.alone(1) else {
        panic!("the green PR enters")
    };
    assert_eq!(prs.remote_main(), green);
    let red = prs.alone(2);
    assert!(matches!(red, Fin::Rojo(_)), "{red:?}");
    assert_eq!(prs.remote_main(), green);
}

/// `[estado]` is no gate key, so the batch admits this PR; the gate refuses
/// its tree before any test.
const REFUSED: (&str, &str) = (
    ".agent-relay/proyecto.toml",
    "gate = \"sh gate.sh\"\njunit = \"r/a.xml\"\n[estado]\npiloto = \"x\"\n",
);

/// A tree refused before any test charges nobody in a batch either: the
/// green PR enters alone and the refused one is returned with its motive.
#[test]
fn a_batch_with_a_refused_tree_leaves_each_pr_to_the_single_path() {
    let prs = Prs::new(&[("one.txt", "1\n"), REFUSED]);
    let admitted = relay_gate::delivery::rechazo_candado_pr(
        &GitCli,
        prs.repo.app(),
        &prs.main,
        &prs.heads[1],
        None,
    );
    assert!(matches!(admitted, Ok(None)), "{admitted:?}");
    let batch = prs.batch(&[1, 2]);
    assert!(
        batch.as_ref().is_err_and(|e| e.contains("estado.piloto")),
        "{batch:?}"
    );
    assert_eq!(prs.remote_main(), prs.main);
    let Fin::Empujado(green) = prs.alone(1) else {
        panic!("the green PR enters")
    };
    assert_eq!(prs.remote_main(), green);
    let refused = prs.alone(2);
    assert!(
        matches!(&refused, Fin::Rojo(d) if d.contains("estado.piloto")),
        "{refused:?}"
    );
    assert_eq!(prs.remote_main(), green);
}

/// A failed batch never repeats: its leader closes on its own in the same
/// turn, so the next batch is one row shorter and the queue drains in as many
/// turns as rows.
#[test]
fn a_refused_batch_drains_one_row_per_turn() {
    use relay_gate::cola::{self, Entrada};
    let prs = Prs::new(&[("one.txt", "1\n"), REFUSED, ("three.txt", "3\n")]);
    let mut rows: Vec<Entrada> = (1..=3_u64)
        .map(|n| {
            serde_json::from_value(serde_json::json!({
                "id": format!("G-{n}"), "seq": n, "proyecto": "/p", "tipo": "merge",
                "head": prs.heads[n as usize - 1], "pr": n, "estado": "encolado",
                "encolado_ts": n as f64,
            }))
            .unwrap()
        })
        .collect();
    let mut batches = Vec::new();
    let mut turns = 0;
    loop {
        let order = cola::orden_por_defecto(&rows);
        let Some(i) = cola::reclamar(&mut rows, &order, 1, 0, 10.0) else {
            break;
        };
        turns += 1;
        assert!(turns <= 3, "a row took a second turn: {rows:?}");
        let (leader, pr) = (rows[i].id.clone(), rows[i].pr.unwrap());
        let mates = cola::lote_candidatos(&rows, &leader, &|_| true, 4);
        if mates.len() > 1 {
            let numeros: Vec<u64> = rows
                .iter()
                .filter(|p| mates.contains(&p.id))
                .filter_map(|p| p.pr)
                .collect();
            assert!(prs.batch(&numeros).is_err());
            batches.push(numeros);
        }
        let (state, detail) = match prs.alone(pr) {
            Fin::Empujado(f) => ("ok", f),
            Fin::Rojo(d) => ("rojo", d),
            other => panic!("{other:?}"),
        };
        cola::terminar(&mut rows, &leader, state, Some(detail), 10.0).unwrap();
    }
    assert_eq!(batches, vec![vec![1, 2, 3], vec![2, 3]]);
    let states: Vec<&str> = rows.iter().map(|p| p.estado.as_str()).collect();
    assert_eq!(states, ["ok", "rojo", "ok"]);
}
