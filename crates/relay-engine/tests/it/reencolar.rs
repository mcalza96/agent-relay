//! MERGE-REENCOLAR-MISMO-HEAD: tras un rojo de merge ajeno a la PR,
//! `mergear --pr N` reencola el mismo head y registra `EncoladaMerge`;
//! el tercer rojo se rechaza; un rojo en un test que la PR sí toca
//! devuelve el pedido como hoy. A través de `mergear`, que ya existe.
//! UNA-REACCION-AL-ROJO: la reacción del motor (`reaccionar_al_rojo`) decide con
//! el mismo dictamen y reencola sin relanzar dev.
//!
//! Montaje como `merge_cli.rs` (recibo con sus eventos, RONDA-POR-HEAD):
//! el primer `mergear` deja Firmada + EncoladaMerge tipadas; el rojo se
//! registra encima y el segundo `mergear` es el que reencola.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::estado::Estado;
use relay_core::evento::{Actor, Evento, Instante, ReturnCause};
use relay_core::ids::{PedidoId, Sha};
use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::Repo;
use relay_engine_base::lanzamiento::ubicacion;
use relay_engine_entrega::merge_cli::{mergear, Mergear};
use relay_git::arbol::GitCli;
use serde_json::json;
use std::path::{Path, PathBuf};

/// The production re-queue effect, wired as the reaction's callback.
fn reencolar_real(
    root: &Path,
    pedido: &str,
    r: &relay_engine::rework::Reencolo,
    exe: &Path,
) -> Result<String, String> {
    relay_engine_entrega::merge_encolar::reencolar_mismo_head(
        root, pedido, &r.project, &r.ticket, &r.pm, r.pr, &r.head, exe,
    )
}

const AHORA: &str = "2026-12-14T12:00:00Z";
const ACTOR: &str = "PM-x";
const FALLO_AJENO: &str = "status_alta_mapa::StatusAltaMapa::test_el_tope_corta_cuando_corresponde";
const FALLO_PROPIO: &str = "pagos::Cobro::test_cobra";
const TEST_ENTREGA: &str = "pagos.Cobro.test_cobra";

struct Caso {
    repo: Repo,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

fn caso() -> Caso {
    let mut repo = Repo::new().unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    repo.git(&["remote", "remove", "origin"]).unwrap();
    repo.write(
        ".agent-relay/proyecto.toml",
        &format!("ui = false\ngestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    repo.commit("base").unwrap();
    let main = repo.head().to_string();
    repo.git(&["update-ref", "refs/remotes/origin/main", main.as_str()])
        .unwrap();
    repo.write("a.txt", "dos\n").unwrap();
    repo.commit("pr").unwrap();
    let head = repo.head().to_string();
    Caso {
        repo,
        gestion,
        root,
        project,
        head,
    }
}

fn lanzar(c: &Caso) {
    let (dir, rama) = ubicacion(&c.project, "T-1");
    let log = format!(
        "{}\n",
        json!({"id": "T-1", "ticket": "T", "pm": ACTOR, "project": c.project,
               "directory": dir, "branch": rama, "base": "main"})
    );
    std::fs::write(c.root.join(".lanzar/log"), log).unwrap();
}

fn recibo(c: &Caso) {
    let d = json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": c.head,
                   "project": c.project, "commit": "c1", "pm": ACTOR, "preview": "",
                   "revision": {"veredicto": "ok", "commit": c.head, "por": ACTOR}});
    crate::recibo_tipado::escribir(&c.root, &d);
    crate::recibo_tipado::aprobar(
        &c.root,
        7,
        &c.head,
        relay_core::evento::ApprovalSource::Supervisor,
        "tecnica",
        None,
    );
}

fn sha(s: &str) -> Sha {
    Sha::nuevo(s).expect("sha")
}

fn pedido_id() -> PedidoId {
    PedidoId::nuevo("T-1").expect("pedido")
}

fn actor() -> Actor {
    Actor::nuevo(ACTOR).expect("actor")
}

fn en() -> Instante {
    Instante::nuevo(AHORA).expect("instante")
}

fn por_pr<'a>(c: &'a Caso, f: &'a FakeGitHub) -> Mergear<'a> {
    Mergear {
        root: &c.root,
        pedido: None,
        pr: Some(7),
        candados_ok: None,
        sin_rojo: None,
        head: None,
        git: &GitCli,
        forja: f,
        relay: Path::new("/no/existe/bin/relay"),
    }
}

/// Primer `mergear`: deja Firmada + EncoladaMerge sobre el head.
fn primer_encolado(c: &Caso, f: &FakeGitHub) {
    let salida = mergear(&por_pr(c, f)).expect("primer encolado");
    assert_eq!(salida["estado"], "merge-encolado", "{salida}");
}

/// Rojo del gate de merge sobre el head: el pedido queda `Devuelto` por el
/// veredicto, no por una revisión. Cada `mergear` ya dejó su `EncoladaMerge`
/// tipada; aquí solo entra el veredicto rojo. `n` numera los orígenes
/// (`origen` es UNIQUE en `eventos`).
fn rojo_merge(c: &Caso, n: u32) {
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).expect("eventos.db");
    relay_log::registrar(
        &mut base,
        &Evento::GateTerminado {
            pedido: pedido_id(),
            head: sha(&c.head),
            verde: false,
            actor: actor(),
            en: en(),
        },
        &format!("rojo-{n}"),
        None,
    )
    .expect("registra el rojo de merge");
    let proy = relay_log::proyeccion::leer(&base, &pedido_id())
        .expect("lee")
        .expect("proyección");
    assert_eq!(
        proy.estado(),
        &Estado::Devuelto,
        "el rojo devuelve el pedido"
    );
}

/// Entrega verde sobre el head con su selección ya computada.
fn entrega_verde(c: &Caso, tests: &[&str]) {
    let fila = json!({
        "inicio": AHORA, "proyecto": "app", "ticket": "T", "pr": 7,
        "clase": "mejora", "sha": c.head, "tree": "t", "etapa": "entrega",
        "modo": "incremental", "resultado": "ok-incremental",
        "tests": tests, "fallos": [],
    });
    relay_log::gate::record_at(&c.gestion, &fila).expect("libro de entrega");
}

/// Fila de merge en rojo sobre el head con el detalle del gate.
fn fila_roja(c: &Caso, fallos: &str) {
    fila_roja_con(
        c,
        &format!("gate rechazado (1); se conserva el worktree; tests fallidos: {fallos}"),
    );
}

/// Fila de merge en rojo sobre el head con un detalle literal. La fila
/// lleva su fusión en `extra` (como la publica el worker): el árbol
/// probado es esa fusión, no el head de `sha`.
fn fila_roja_con(c: &Caso, detalle: &str) {
    fila_roja_con_fusion(c, detalle, c.head.as_str());
}

/// Fila de merge en rojo sobre el head con una fusión dada.
fn fila_roja_con_fusion(c: &Caso, detalle: &str, fusion: &str) {
    let mut extra = serde_json::Map::new();
    extra.insert("fusion".to_string(), serde_json::json!(fusion));
    let nuevo = relay_gate::cola::Nuevo {
        proyecto: c.project.display().to_string(),
        nombre: "app".into(),
        sha: Some(c.head.clone()),
        tipo: "merge".into(),
        head: Some(c.head.clone()),
        pr: Some(7),
        ticket: Some("T".into()),
        clase: Some("mejora".into()),
        quien: Some(ACTOR.into()),
        etapa: Some("merge".into()),
        extra,
        ahora_ts: 0.0,
        ahora_iso: AHORA.into(),
    };
    let salida = relay_gate::cola_io::enqueue(&c.gestion, nuevo, AHORA).expect("encola");
    relay_gate::cola_io::record_verdict(&c.gestion, &salida.fila.id, "rojo", detalle, 0.0)
        .expect("veredicto");
    // Como el worker tras el rojo: la fila queda en `rojo` (terminal, con
    // historia). Sin esto el reencolado dedupplicaría sobre la fila viva en
    // vez de abrir una nueva.
    let mut filas = relay_gate::cola_io::leer(&c.gestion).expect("lee la cola");
    let fila = filas
        .iter_mut()
        .find(|f| f.id == salida.fila.id)
        .expect("fila roja");
    fila.estado = "rojo".into();
    // Como el worker tras la fusión: la fila viva (la del primer encolado,
    // que el dedup devuelve) lleva la fusión publicada en su resto.
    fila.resto
        .insert("fusion".to_string(), serde_json::json!(fusion));
    relay_gate::cola_io::escribir(&c.gestion, &filas).expect("cierra la fila en rojo");
}

/// Segundo commit del PR (su padre ya no es main) y una fusión sintetizada
/// con primer padre `origin/main`: el árbol probado cuelga del main actual
/// aunque el head no. Deja `c.head` en el segundo commit y devuelve la fusión.
fn fusion_sobre_main(c: &mut Caso) -> String {
    c.repo.write("a.txt", "tres\n").unwrap();
    c.repo.commit("pr2").unwrap();
    let head = c.repo.head().to_string();
    let main = c
        .repo
        .git(&["rev-parse", "refs/remotes/origin/main"])
        .unwrap();
    let tree = c.repo.git(&["write-tree"]).unwrap();
    let fusion = c
        .repo
        .git(&[
            "commit-tree",
            &tree,
            "-p",
            &main,
            "-p",
            &head,
            "-m",
            "fusion sintetizada",
        ])
        .unwrap();
    c.head = head;
    fusion
}

fn encoladas_merge(c: &Caso) -> i64 {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).expect("db");
    base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE pedido = 'T-1' AND tipo = 'EncoladaMerge'",
        [],
        |f| f.get(0),
    )
    .expect("conteo")
}

/// Tras un rojo ajeno a la PR, `mergear --pr N` reencola el mismo head y
/// registra `EncoladaMerge` (una vez por llamada, sin nuevo dev).
#[test]
fn tras_rojo_ajeno_mergear_reencola_el_mismo_head() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja(&c, FALLO_AJENO);
    let antes: Vec<String> = relay_gate::cola_io::leer(&c.gestion)
        .unwrap()
        .into_iter()
        .map(|x| x.id)
        .collect();
    let salida = mergear(&por_pr(&c, &f)).expect("reencola el mismo head");
    assert_eq!(salida["estado"], "merge-encolado", "{salida}");
    let despues: Vec<String> = relay_gate::cola_io::leer(&c.gestion)
        .unwrap()
        .into_iter()
        .map(|x| x.id)
        .collect();
    assert_eq!(
        despues.len(),
        antes.len() + 1,
        "una fila nueva, sin relanzar dev"
    );
    let nueva = relay_gate::cola_io::leer(&c.gestion)
        .unwrap()
        .into_iter()
        .find(|x| !antes.contains(&x.id))
        .expect("fila nueva");
    assert_eq!(
        nueva.head.as_deref(),
        Some(c.head.as_str()),
        "el mismo head"
    );
    assert_eq!(encoladas_merge(&c), 2, "registra EncoladaMerge");
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).expect("db");
    let proy = relay_log::proyeccion::leer(&base, &pedido_id())
        .expect("lee")
        .expect("proyección");
    assert_eq!(proy.estado(), &Estado::EnColaMerge);
}

/// El tercer rojo sobre el mismo head se rechaza: el pedido vuelve como
/// hoy y no se encola nada.
#[test]
fn el_tercer_rojo_sobre_el_mismo_head_se_rechaza() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja(&c, FALLO_AJENO);
    mergear(&por_pr(&c, &f)).expect("primer reencolado");
    // Segundo rojo y segundo reencolado: el tope son dos.
    rojo_merge(&c, 2);
    mergear(&por_pr(&c, &f)).expect("segundo reencolado");
    rojo_merge(&c, 3);
    let filas_antes = relay_gate::cola_io::leer(&c.gestion).unwrap().len();
    let e = mergear(&por_pr(&c, &f)).expect_err("el tercer rojo se rechaza");
    assert!(e.contains("tercer rojo"), "{e}");
    assert_eq!(
        relay_gate::cola_io::leer(&c.gestion).unwrap().len(),
        filas_antes,
        "nada encolado al tercer rojo"
    );
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).expect("db");
    let proy = relay_log::proyeccion::leer(&base, &pedido_id())
        .expect("lee")
        .expect("proyección");
    assert_eq!(
        proy.estado(),
        &Estado::Devuelto,
        "el pedido vuelve como hoy"
    );
}

/// Un rojo en un test que la PR sí toca devuelve el pedido como hoy: sin
/// reencolado.
#[test]
fn el_rojo_en_un_test_tocado_devuelve_el_pedido_como_hoy() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja(&c, FALLO_PROPIO);
    let filas_antes = relay_gate::cola_io::leer(&c.gestion).unwrap().len();
    let e = mergear(&por_pr(&c, &f)).expect_err("el rojo propio no reencola");
    assert!(e.contains("toca tests de la PR"), "{e}");
    assert_eq!(
        relay_gate::cola_io::leer(&c.gestion).unwrap().len(),
        filas_antes,
        "nada encolado ante rojo propio"
    );
    assert_eq!(encoladas_merge(&c), 1, "sin EncoladaMerge nueva");
}

/// Main avanzó desde el rojo (la fusión roja ya no tiene a `origin/main`
/// como base): el mismo head reencola aunque el rojo toque tests de la PR
/// o no nombre tests; el gate vuelve a juzgar sobre el main nuevo.
#[test]
fn con_main_nuevo_el_rojo_propio_reencola_el_mismo_head() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja(&c, FALLO_PROPIO);
    let viejo = c
        .repo
        .git(&["rev-parse", "refs/remotes/origin/main"])
        .unwrap();
    std::fs::write(c.project.join("b.txt"), "arreglo en main\n").unwrap();
    let arbol = c.repo.git(&["write-tree"]).unwrap();
    let nuevo = c
        .repo
        .git(&["commit-tree", &arbol, "-p", &viejo, "-m", "fix main"])
        .unwrap();
    c.repo
        .git(&["update-ref", "refs/remotes/origin/main", &nuevo])
        .unwrap();
    mergear(&por_pr(&c, &f)).expect("main nuevo reencola el mismo head");
    assert_eq!(encoladas_merge(&c), 2, "una EncoladaMerge nueva");
}

/// ROJO-LEE-FUSION: un rojo propio sobre la fusión probada (primer padre
/// = `origin/main`) no reencola, aunque el head de la PR no cuelgue de
/// main. Sobre el head, el dictamen veía «main avanzó» siempre.
#[test]
fn un_rojo_propio_no_reencola_cuando_la_fusion_cuelga_del_main_actual() {
    let mut c = caso();
    let fusion = fusion_sobre_main(&mut c);
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja_con_fusion(
        &c,
        &format!("gate rechazado (1); se conserva el worktree; tests fallidos: {FALLO_PROPIO}"),
        &fusion,
    );
    let e = mergear(&por_pr(&c, &f)).expect_err("el rojo propio no reencola");
    assert!(e.contains("toca tests de la PR"), "{e}");
    assert_eq!(encoladas_merge(&c), 1, "sin EncoladaMerge nueva");
}

/// ROJO-LEE-FUSION: la misma fila, con `origin/main` ya adelantado al
/// primer padre de la fusión, sí reencola el mismo head.
#[test]
fn un_rojo_propio_reencola_cuando_main_avanza_sobre_la_fusion() {
    let mut c = caso();
    let fusion = fusion_sobre_main(&mut c);
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja_con_fusion(
        &c,
        &format!("gate rechazado (1); se conserva el worktree; tests fallidos: {FALLO_PROPIO}"),
        &fusion,
    );
    let viejo_main = c
        .repo
        .git(&["rev-parse", "refs/remotes/origin/main"])
        .unwrap();
    let arbol = c.repo.git(&["write-tree"]).unwrap();
    let nuevo_main = c
        .repo
        .git(&[
            "commit-tree",
            &arbol,
            "-p",
            &viejo_main,
            "-m",
            "main avanza",
        ])
        .unwrap();
    c.repo
        .git(&["update-ref", "refs/remotes/origin/main", &nuevo_main])
        .unwrap();
    let salida = mergear(&por_pr(&c, &f)).expect("main adelantado reencola");
    assert_eq!(salida["estado"], "merge-encolado", "{salida}");
    assert_eq!(encoladas_merge(&c), 2, "una EncoladaMerge nueva");
}

/// ROJO-LEE-FUSION: `rojo_de` lee el rojo sobre la fusión: la fila del
/// libro se encuentra por la fusión (el libro no guarda el head) y sus
/// fallos son los del rojo, aunque el detalle no nombre tests.
#[test]
fn el_rojo_de_merge_se_lee_sobre_la_fusion_probada() {
    let c = caso();
    let fusion = "fusion-sintetica-001";
    fila_roja_con_fusion(&c, "gate rechazado (1); se conserva el worktree", fusion);
    relay_log::gate::record_at(
        &c.gestion,
        &json!({
            "inicio": AHORA, "proyecto": "app", "ticket": "T", "pr": 7,
            "clase": "mejora", "sha": fusion, "tree": "t", "etapa": "mergear",
            "modo": "incremental", "resultado": "rojo",
            "tests": [], "fallos": [FALLO_PROPIO],
        }),
    )
    .expect("libro de la fusion");
    let leido =
        relay_engine_servicio::reencolar::rojo_de(&c.gestion, &c.head).expect("fila roja del head");
    assert_eq!(leido.fusion.as_deref(), Some(fusion));
    assert!(leido.juez.is_some(), "la fila del libro es la de la fusion");
    assert_eq!(leido.fallos, vec![FALLO_PROPIO.to_string()]);
}

/// El dictamen de main: base de la fusión distinta de `origin/main`.
#[test]
fn main_avanzo_compara_la_base_de_la_fusion_con_origin_main() {
    let c = caso();
    let base = c
        .repo
        .git(&["rev-parse", "refs/remotes/origin/main"])
        .unwrap();
    let gc = GitCli;
    assert!(!relay_engine_servicio::reencolar::main_avanzo(
        &gc, &c.project, &c.head
    ));
    c.repo
        .git(&["update-ref", "refs/remotes/origin/main", &c.head])
        .unwrap();
    assert!(relay_engine_servicio::reencolar::main_avanzo(
        &gc, &c.project, &c.head
    ));
    assert!(!relay_engine_servicio::reencolar::main_avanzo(
        &gc,
        &c.project,
        "no-existe"
    ));
    let _ = base;
}

/// Una devolución de revisión no reencola: `revisar devuelve` sigue sin
/// vía de vuelta aunque el head esté firmado y verde en entrega.
#[test]
fn la_devolucion_de_revision_no_reencola() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    // Devolución de revisión (sin GateTerminado): sobre la encolada que
    // dejó `mergear`, el Devuelto del PM.
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).expect("eventos.db");
    relay_log::registrar(
        &mut base,
        &Evento::Devuelto {
            pedido: pedido_id(),
            motivo: "revisión del PM".into(),
            actor: actor(),
            en: en(),
            cause: None,
        },
        "revision",
        None,
    )
    .expect("registra la devolución de revisión");
    entrega_verde(&c, &[TEST_ENTREGA]);
    let e = mergear(&por_pr(&c, &f)).expect_err("la revisión no reencola");
    assert!(e.contains("no vino del gate de merge"), "{e}");
    assert_eq!(encoladas_merge(&c), 1, "sin EncoladaMerge nueva");
}

/// El actor del reencolado es el PM del pedido o el PO.
#[test]
fn el_reencolado_exige_al_pm_o_al_po() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja(&c, FALLO_AJENO);
    let criterio = |actor| relay_engine_servicio::reencolar::Criterio {
        root: &c.root,
        gestion: &c.gestion,
        pedido: "T-1",
        head: &c.head,
        pm: Some(ACTOR),
        actor,
    };
    assert!(relay_engine_servicio::reencolar::dictamen(&criterio(None)).is_ok());
    assert!(relay_engine_servicio::reencolar::dictamen(&criterio(Some(ACTOR))).is_ok());
    let e = relay_engine_servicio::reencolar::dictamen(&criterio(Some("dev-ajeno")))
        .expect_err("un tercero no reencola");
    assert!(e.contains("solo el PM del pedido o el PO"), "{e}");
}

/// Un rojo sin resultados (JUnit ausente: la corrida no juzgó ningún test)
/// se reencola sobre el mismo head; un rojo sin detalle de otro tipo sigue
/// rechazado.
#[test]
fn el_rojo_sin_resultados_reencola_y_el_rojo_mudo_no() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja_con(&c, "gate rechazado (1); se conserva el worktree");
    let e = mergear(&por_pr(&c, &f)).expect_err("un rojo mudo no reencola");
    assert!(e.contains("no nombra tests fallidos"), "{e}");
    fila_roja_con(&c, relay_gate::delivery::NO_RESULTS_FULL);
    let salida = mergear(&por_pr(&c, &f)).expect("el rojo sin resultados reencola");
    assert_eq!(salida["estado"], "merge-encolado", "{salida}");
    assert_eq!(encoladas_merge(&c), 2, "registra EncoladaMerge");
}

/// UNA-REACCION-AL-ROJO: la reacción al rojo (`reaccionar_al_rojo`) usa el mismo
/// dictamen que el guard de `mergear`: un rojo ajeno reencola el mismo head
/// sin relanzar dev, y la segunda entrada no repite la reacción.
#[test]
fn la_reaccion_al_rojo_reencola_una_vez_y_no_relanza_dev() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja(&c, FALLO_AJENO);
    let antes: Vec<String> = relay_gate::cola_io::leer(&c.gestion)
        .unwrap()
        .into_iter()
        .map(|x| x.id)
        .collect();
    let obra = relay_engine::rework::reaccionar_al_rojo_con(
        &c.root,
        "T-1",
        Path::new("/no/existe/bin/relay"),
        &reencolar_real,
    )
    .unwrap();
    assert!(
        matches!(obra, relay_engine::rework::Reaccion::Reencolado { .. }),
        "{obra:?}"
    );
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let n: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = 'T-1' AND tipo = 'Reintentado'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(n, 0, "sin dev: no Reintentado");
    let despues = relay_gate::cola_io::leer(&c.gestion).unwrap();
    assert_eq!(despues.len(), antes.len() + 1, "una fila nueva");
    let nueva = despues
        .iter()
        .find(|x| !antes.contains(&x.id))
        .expect("fila nueva");
    assert_eq!(nueva.head.as_deref(), Some(c.head.as_str()));
    // Segunda entrada: el pedido ya está EnColaMerge y no se repite.
    let otra = relay_engine::rework::reaccionar_al_rojo_con(
        &c.root,
        "T-1",
        Path::new("/no/existe/bin/relay"),
        &reencolar_real,
    )
    .unwrap();
    assert_eq!(
        otra,
        relay_engine::rework::Reaccion::Rework(relay_engine::rework::Obra::Ignorado)
    );
    assert_eq!(
        relay_gate::cola_io::leer(&c.gestion).unwrap().len(),
        despues.len()
    );
}

/// Deja terminal la fila viva del primer encolado: en producción ya corrió.
fn cerrar_filas(c: &Caso) {
    let mut filas = relay_gate::cola_io::leer(&c.gestion).unwrap();
    for f in &mut filas {
        if f.estado == "encolado" {
            f.estado = "rojo".into();
        }
    }
    relay_gate::cola_io::escribir(&c.gestion, &filas).unwrap();
}

fn reintentados(c: &Caso) -> i64 {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE pedido = 'T-1' AND tipo = 'Reintentado'",
        [],
        |f| f.get(0),
    )
    .unwrap()
}

fn estado(c: &Caso) -> Estado {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_log::proyeccion::leer(&base, &pedido_id())
        .unwrap()
        .expect("proyección")
        .estado()
        .clone()
}

/// Un rojo ajeno listo para reaccionar: pedido devuelto, head firmado, entrega
/// verde y fila roja con un fallo de otro módulo.
fn rojo_ajeno(c: &Caso) {
    lanzar(c);
    recibo(c);
    let f = FakeGitHub::default();
    primer_encolado(c, &f);
    rojo_merge(c, 1);
    entrega_verde(c, &[TEST_ENTREGA]);
    fila_roja(c, FALLO_AJENO);
    cerrar_filas(c);
}

/// UNA-REACCION-AL-ROJO: la reacción y el drenador son la misma decisión; en
/// cualquier orden queda un solo merge vivo, el mismo estado y ningún dev.
#[test]
fn el_mismo_rojo_da_la_misma_salida_en_cualquier_orden() {
    let reaccion_primero = caso();
    rojo_ajeno(&reaccion_primero);
    let uno = relay_engine::rework::reaccionar_al_rojo_con(
        &reaccion_primero.root,
        "T-1",
        Path::new("/no/existe/bin/relay"),
        &reencolar_real,
    )
    .unwrap();
    assert!(
        matches!(uno, relay_engine::rework::Reaccion::Reencolado { .. }),
        "{uno:?}"
    );
    relay_engine_entrega::merge_auto::encolar_listas(
        &reaccion_primero.root,
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap();

    let drenador_primero = caso();
    rojo_ajeno(&drenador_primero);
    relay_engine_entrega::merge_auto::encolar_listas(
        &drenador_primero.root,
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap();
    let dos = relay_engine::rework::reaccionar_al_rojo_con(
        &drenador_primero.root,
        "T-1",
        Path::new("/no/existe/bin/relay"),
        &reencolar_real,
    )
    .unwrap();
    assert_eq!(
        dos,
        relay_engine::rework::Reaccion::Rework(relay_engine::rework::Obra::Ignorado)
    );

    for c in [&reaccion_primero, &drenador_primero] {
        assert_eq!(estado(c), Estado::EnColaMerge);
        assert_eq!(reintentados(c), 0, "sin dev relaunch");
        let vivas = relay_gate::cola_io::leer(&c.gestion)
            .unwrap()
            .into_iter()
            .filter(|f| ["encolado", "corriendo", "espera"].contains(&f.estado.as_str()))
            .count();
        assert_eq!(vivas, 1, "un solo merge vivo");
    }
}

/// Un Devuelto por revisión sin fila de merge del head: `rojo_de` no tiene
/// fila que leer y responde `None`; antes hacía `swap_remove` sobre la lista
/// vacía y entraba en pánico (`merge_encolar` → `dictamen` → `hechos`).
#[test]
fn devuelto_por_revision_sin_fila_de_merge_no_entra_en_panico() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).expect("eventos.db");
    relay_log::registrar(
        &mut base,
        &Evento::Devuelto {
            pedido: pedido_id(),
            motivo: "revisión del PM".into(),
            actor: actor(),
            en: en(),
            cause: Some(ReturnCause::Review),
        },
        "revision",
        None,
    )
    .expect("registra la devolución de revisión");
    let criterio = relay_engine_servicio::reencolar::Criterio {
        root: &c.root,
        gestion: &c.gestion,
        pedido: "T-1",
        head: &c.head,
        pm: Some(ACTOR),
        actor: None,
    };
    let h = relay_engine_servicio::reencolar::hechos(&criterio).expect("hechos sin fila de merge");
    assert!(!h.origen_merge, "sin gate de merge no hay origen merge");
    let e =
        relay_engine_servicio::reencolar::dictamen(&criterio).expect_err("la revisión no reencola");
    assert!(e.contains("no vino del gate de merge"), "{e}");
}

/// Sin entrega verde no hay reencolado ni con rojo sin resultados: la base
/// exigía la entrega verde antes de mirar el rojo.
#[test]
fn el_rojo_sin_resultados_sin_entrega_verde_no_reencola() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    fila_roja_con(&c, relay_gate::delivery::NO_RESULTS_FULL);
    let filas_antes = relay_gate::cola_io::leer(&c.gestion).unwrap().len();
    let e = mergear(&por_pr(&c, &f)).expect_err("sin entrega verde no reencola");
    assert!(e.contains("sin gate de entrega verde"), "{e}");
    assert_eq!(
        relay_gate::cola_io::leer(&c.gestion).unwrap().len(),
        filas_antes,
        "nada encolado sin entrega verde"
    );
}

/// UNA-REACCION-AL-ROJO: un rojo heredado de main (`rojo-base`) llega al
/// dictamen y reencola el mismo head, sin relanzar dev.
#[test]
fn la_reaccion_reencola_un_rojo_heredado_de_main() {
    let c = caso();
    lanzar(&c);
    recibo(&c);
    let f = FakeGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja(&c, FALLO_PROPIO);
    // El gate clasifica el rojo como heredado cuando todo fallo ya falla en main.
    let mut filas = relay_gate::cola_io::leer(&c.gestion).unwrap();
    for fila in &mut filas {
        if fila.tipo == "merge" && fila.head.as_deref() == Some(c.head.as_str()) {
            fila.estado = "rojo-base".into();
        }
    }
    relay_gate::cola_io::escribir(&c.gestion, &filas).unwrap();
    cerrar_filas(&c);
    let antes = relay_gate::cola_io::leer(&c.gestion).unwrap().len();
    let obra = relay_engine::rework::reaccionar_al_rojo_con(
        &c.root,
        "T-1",
        Path::new("/no/existe/bin/relay"),
        &reencolar_real,
    )
    .unwrap();
    assert!(
        matches!(obra, relay_engine::rework::Reaccion::Reencolado { .. }),
        "{obra:?}"
    );
    assert_eq!(reintentados(&c), 0, "sin dev relaunch");
    assert_eq!(
        relay_gate::cola_io::leer(&c.gestion).unwrap().len(),
        antes + 1,
        "una fila nueva con el mismo head"
    );
}
