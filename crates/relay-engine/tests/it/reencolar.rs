//! MERGE-REENCOLAR-MISMO-HEAD: tras un rojo de merge ajeno a la PR,
//! `mergear --pr N` reencola el mismo head y registra `EncoladaMerge`;
//! el tercer rojo se rechaza; un rojo en un test que la PR sí toca
//! devuelve el pedido como hoy. A través de `mergear`, que ya existe.
//!
//! Montaje como `merge_cli.rs` (recibos en archivos): el primer `mergear`
//! deja Firmada + EncoladaMerge; el rojo se registra encima y el segundo
//! `mergear` es el que reencola.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::estado::Estado;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{PedidoId, Sha};
use relay_core::testkit::github::FalsoGitHub;
use relay_engine::lanzamiento::ubicacion;
use relay_engine::merge_cli::{mergear, Mergear};
use relay_git::arbol::GitCli;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

const AHORA: &str = "2026-12-14T12:00:00Z";
const ACTOR: &str = "PM-x";
const FALLO_AJENO: &str = "status_alta_mapa::StatusAltaMapa::test_el_tope_corta_cuando_corresponde";
const FALLO_PROPIO: &str = "pagos::Cobro::test_cobra";
const TEST_ENTREGA: &str = "pagos.Cobro.test_cobra";

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Caso {
    _d: tempfile::TempDir,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    let project = base.join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("ui = false\ngestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let main = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    std::fs::write(
        gestion.join(".sesiones/aprobaciones.jsonl"),
        format!("{}\n", json!({"pr": 7, "sha": head, "por": "tecnica"})),
    )
    .unwrap();
    Caso {
        _d: d,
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
                   "project": c.project, "commit": "c1", "pm": ACTOR, "preview": ""});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), d.to_string()).unwrap();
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

fn por_pr<'a>(c: &'a Caso, f: &'a FalsoGitHub) -> Mergear<'a> {
    Mergear {
        root: &c.root,
        pedido: None,
        pr: Some(7),
        candados_ok: None,
        sin_rojo: None,
        head: None,
        merge_auto: false,
        git: &GitCli,
        forja: f,
        relay: Path::new("/no/existe/bin/relay"),
    }
}

/// Primer `mergear`: deja Firmada + EncoladaMerge sobre el head.
fn primer_encolado(c: &Caso, f: &FalsoGitHub) {
    let salida = mergear(&por_pr(c, f)).expect("primer encolado");
    assert_eq!(salida["estado"], "merge-encolado", "{salida}");
}

/// Rojo del gate de merge sobre el head: el pedido queda `Devuelto` por el
/// veredicto, no por una revisión. La primera encolada (solo archivos, sin
/// base) no deja huella tipada; se registra la `EncoladaMerge` que
/// producción sí caminó al encolar y encima el veredicto rojo. `n`
/// numera los orígenes (`origen` es UNIQUE en `eventos`).
fn rojo_merge(c: &Caso, n: u32) {
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).expect("eventos.db");
    relay_log::registrar(
        &mut base,
        &Evento::EncoladaMerge {
            pedido: pedido_id(),
            actor: actor(),
            en: en(),
        },
        &format!("encolada-{n}"),
        None,
    )
    .expect("registra la encolada previa al rojo");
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

/// Fila de merge en rojo sobre el head con un detalle literal.
fn fila_roja_con(c: &Caso, detalle: &str) {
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
        extra: Default::default(),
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
    relay_gate::cola_io::escribir(&c.gestion, &filas).expect("cierra la fila en rojo");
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
    let f = FalsoGitHub::default();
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
    let f = FalsoGitHub::default();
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
    let f = FalsoGitHub::default();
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
    let f = FalsoGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja(&c, FALLO_PROPIO);
    let viejo = git(&c.project, &["rev-parse", "refs/remotes/origin/main"]);
    std::fs::write(c.project.join("b.txt"), "arreglo en main\n").unwrap();
    let arbol = git(&c.project, &["write-tree"]);
    let nuevo = git(
        &c.project,
        &["commit-tree", &arbol, "-p", &viejo, "-m", "fix main"],
    );
    git(
        &c.project,
        &["update-ref", "refs/remotes/origin/main", &nuevo],
    );
    mergear(&por_pr(&c, &f)).expect("main nuevo reencola el mismo head");
    assert_eq!(encoladas_merge(&c), 2, "una EncoladaMerge nueva");
}

/// El dictamen de main: base de la fusión distinta de `origin/main`.
#[test]
fn main_avanzo_compara_la_base_de_la_fusion_con_origin_main() {
    let c = caso();
    let base = git(&c.project, &["rev-parse", "refs/remotes/origin/main"]);
    let gc = GitCli;
    assert!(!relay_engine::reencolar::main_avanzo(
        &gc, &c.project, &c.head
    ));
    git(
        &c.project,
        &["update-ref", "refs/remotes/origin/main", &c.head],
    );
    assert!(relay_engine::reencolar::main_avanzo(
        &gc, &c.project, &c.head
    ));
    assert!(!relay_engine::reencolar::main_avanzo(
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
    let f = FalsoGitHub::default();
    primer_encolado(&c, &f);
    // Devolución de revisión (sin GateTerminado): la encolada que
    // producción sí caminó y encima el Devuelto del PM.
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).expect("eventos.db");
    relay_log::registrar(
        &mut base,
        &Evento::EncoladaMerge {
            pedido: pedido_id(),
            actor: actor(),
            en: en(),
        },
        "encolada-revision",
        None,
    )
    .expect("registra la encolada previa a la revisión");
    relay_log::registrar(
        &mut base,
        &Evento::Devuelto {
            pedido: pedido_id(),
            motivo: "revisión del PM".into(),
            actor: actor(),
            en: en(),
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
    let f = FalsoGitHub::default();
    primer_encolado(&c, &f);
    rojo_merge(&c, 1);
    entrega_verde(&c, &[TEST_ENTREGA]);
    fila_roja(&c, FALLO_AJENO);
    let criterio = |actor| relay_engine::reencolar::Criterio {
        root: &c.root,
        gestion: &c.gestion,
        pedido: "T-1",
        pr: 7,
        head: &c.head,
        pm: Some(ACTOR),
        actor,
    };
    assert!(relay_engine::reencolar::dictamen(&criterio(None)).is_ok());
    assert!(relay_engine::reencolar::dictamen(&criterio(Some(ACTOR))).is_ok());
    let e = relay_engine::reencolar::dictamen(&criterio(Some("dev-ajeno")))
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
    let f = FalsoGitHub::default();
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
