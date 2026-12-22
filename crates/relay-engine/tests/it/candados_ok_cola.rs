//! CANDADOS-OK-A-COLA: the `--candados-ok` motive stamped by `aprobar`
//! reaches the automatic merge queue row (and its chain), over the same
//! head and the same pedidos. A PR that deletes assertions queues only
//! with the motive; without it the auto-merge refuses as always.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::Repo;
use relay_engine::merge_previo::Previo;
use relay_engine_base::firma_ops::candados_ok_vigente;
use relay_engine_base::firmante::{Firmante, Sistema};
use relay_engine_entrega::aprobar::{aprobar, Aprobacion};
use relay_engine_entrega::merge_auto::{encolar_listas, Resultado, Veredicto};
use relay_engine_entrega::merge_encolar::{encolar_merge, Encargo, Salida};
use relay_gate::cola::Entrada;
use relay_git::arbol::{Git, GitCli};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const MOTIVO: &str = "M-17844: asserts movidos a test_y";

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
    _repo: Repo,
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
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    // Sin UI pero con zona protegida: la firma tecnica es exigible y el
    // juicio es determinista (mismo fixture que merge_encolar::caso_firma).
    repo.write(
        ".agent-relay/proyecto.toml",
        &format!(
            "gestion = '{}'\nui = false\n[firma]\nzonas = [\"a.txt\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    repo.write(
        "tests/test_x.py",
        "def test_x():\n    assert uno\n    assert dos\n    assert tres\n",
    )
    .unwrap();
    repo.commit("base").unwrap();
    let main = repo.head().to_string();
    repo.git(&["update-ref", "refs/remotes/origin/main", main.as_str()])
        .unwrap();
    // El PR: toca la zona firmada y borra los tres asserts.
    repo.write("a.txt", "dos\n").unwrap();
    repo.write("tests/test_x.py", "def test_x():\n    pass\n")
        .unwrap();
    repo.commit("pr").unwrap();
    let head = repo.head().to_string();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!("{}\n", json!({"id": "T-1", "project": project})),
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/T-1.delivery"),
        json!({"id": "T-1", "pr": 7, "status": "delivered",
               "pr_head": head, "project": project, "commit": "c1"})
        .to_string(),
    )
    .unwrap();
    Caso {
        _repo: repo,
        gestion,
        root,
        project,
        head,
    }
}

fn firmar(c: &Caso, candados_ok: Option<&str>) -> Value {
    firmar_en(c, &c.head, candados_ok).unwrap()
}

fn firmar_en(c: &Caso, sha: &str, candados_ok: Option<&str>) -> Result<Value, String> {
    let s = Nadie;
    let f = Firmante {
        root: &c.root,
        adapters: &[],
        propio: "opencode",
        sistema: &s,
    };
    let forja = FakeGitHub::default();
    aprobar(&Aprobacion {
        root: &c.root,
        pr: 7,
        sha,
        nota: None,
        candados_ok,
        sin_preview: false,
        buzon: "claude",
        firmante: &f,
        git: &GitCli,
        forja: &forja,
        relay: Path::new("/no/existe/bin/relay"),
        sin_revisores: None,
    })
}

/// Stages the signature directly in the event log, bypassing `aprobar`:
/// the drainer tests below pin the merge gate over a head signed without
/// `--candados-ok`, a signature APROBAR-VE-CANDADOS now refuses upfront.
fn firmar_directo(c: &Caso) {
    crate::recibo_tipado::aprobar(
        &c.root,
        7,
        &c.head,
        relay_core::evento::ApprovalSource::Supervisor,
        "tecnica",
        None,
    );
}

/// `Approved` events recorded for this case's root.
fn eventos_aprobada(c: &Caso) -> i64 {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&c.root)) else {
        return 0;
    };
    base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE tipo = 'Approved'",
        [],
        |f| f.get(0),
    )
    .unwrap_or(0)
}

/// FLUJO-COLA-AL-MOTOR: `aprobar` records the signature and wakes the
/// drainer; the drainer's sweep is the one enqueue decision.
fn drenar(c: &Caso) -> Vec<(u64, Veredicto)> {
    encolar_listas(
        &c.root,
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap()
}

fn encolado(c: &Caso) -> String {
    match drenar(c).as_slice() {
        [(7, Veredicto::Procede(Resultado::Encolado(id)))] => id.clone(),
        otro => panic!("{otro:?}"),
    }
}

fn filas(c: &Caso) -> Vec<Entrada> {
    relay_gate::cola_io::leer(&c.gestion).unwrap()
}

fn fila(c: &Caso, id: &str) -> Entrada {
    filas(c).into_iter().find(|f| f.id == id).unwrap()
}

/// The encolar path a second `mergear` (no flag) travels: same resolution,
/// no explicit motive.
fn encolar_sin_flag(c: &Caso, f: &FakeGitHub) -> Salida {
    encolar_con(c, f, &GitCli)
}

/// [`encolar_sin_flag`] over an injected git (a double that can act mid-pass).
fn encolar_con(c: &Caso, f: &FakeGitHub, git: &dyn Git) -> Salida {
    encolar_con_candados(c, f, git, None)
}

/// [`encolar_con`] with the explicit `--candados-ok` motive, as `mergear`
/// passes it.
fn encolar_con_candados(
    c: &Caso,
    f: &FakeGitHub,
    git: &dyn Git,
    candados_ok: Option<&str>,
) -> Salida {
    encolar_merge(&Encargo {
        previo: Previo {
            project: &c.project,
            root: &c.root,
            gestion: &c.gestion,
            pr: 7,
            head: Some(&c.head),
            candados_ok,
            merge_auto: false,
            git,
            forja: f,
        },
        ticket: Some("T-1"),
        pm: Some("PM-x"),
        request_id: Some("T-1"),
        sin_rojo: None,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap()
}

/// Git double that runs `hacer` once, when `disparo` runs: the seal landing
/// in the middle of the precheck, as `aprobar` in another process does.
struct SellaEnMedio<'a> {
    disparo: &'static str,
    hecho: std::cell::Cell<bool>,
    hacer: &'a dyn Fn(),
}

impl Git for SellaEnMedio<'_> {
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
        if !self.hecho.get() && args.join(" ").starts_with(self.disparo) {
            self.hecho.set(true);
            (self.hacer)();
        }
        GitCli.correr(repo, args)
    }
}

#[test]
fn aprobar_con_candados_ok_encola_el_merge_automatico_con_el_motivo() {
    let c = caso();
    // El PR realmente borra asserts contra origin/main.
    let sin_motivo =
        relay_gate::borrados::revisar(&GitCli, &c.project, &c.head, None, "tests/*").unwrap();
    assert!(
        matches!(sin_motivo, relay_gate::borrados::Salida::Rechazo(_, _)),
        "{sin_motivo:?}"
    );

    let fila_firma = firmar(&c, Some(MOTIVO));
    assert_eq!(
        fila_firma["merge_auto"], "drenador-despertado",
        "{fila_firma}"
    );
    let id = encolado(&c);
    let encolada = fila(&c, &id);
    assert_eq!(encolada.estado, "encolado");
    assert_eq!(
        encolada.resto.get("candados_ok").and_then(Value::as_str),
        Some(MOTIVO),
        "{encolada:?}"
    );
    // La lectura del sello vigente encuentra el motivo sellado por aprobar.
    assert_eq!(
        candados_ok_vigente(&c.root, 7, None, Some(&c.head))
            .unwrap()
            .as_deref(),
        Some(MOTIVO)
    );
    // La cadena no rechaza por candados con el motivo de la fila.
    let con_motivo = relay_gate::borrados::revisar(
        &GitCli,
        &c.project,
        &c.head,
        encolada.resto.get("candados_ok").and_then(Value::as_str),
        "tests/*",
    )
    .unwrap();
    assert!(
        matches!(con_motivo, relay_gate::borrados::Salida::Pasa(Some(_))),
        "{con_motivo:?}"
    );
    // Un segundo mergear sin el flag no rechaza: el sello llega a la cola.
    let f = FakeGitHub::default();
    match encolar_sin_flag(&c, &f) {
        Salida::Encolado(otra) => assert_eq!(otra, id),
        Salida::Rechazado(m) | Salida::Pendiente(m) => {
            panic!("el segundo encolar no encolo: {m}")
        }
    }
    assert_eq!(filas(&c).len(), 1);
}

/// CANDADOS-OK-PERDIDO: the `--candados-ok` of `mergear` is a fact of the
/// head, sealed on its receipts (the one writer, `sello_candados`), not a
/// field of the queue row. The row can go (the merge veto retired it in the
/// incident); a later `mergear` of the same head still merges.
#[test]
fn mergear_con_candados_ok_sella_el_head_y_el_siguiente_mergear_lo_respeta() {
    let c = caso();
    let f = FakeGitHub::default();
    // La firma del PO ya está; lo que falta es la autorización de candados.
    firmar_directo(&c);
    // Sin el flag, el PR que borra asserts se rechaza.
    match encolar_con_candados(&c, &f, &GitCli, None) {
        Salida::Rechazado(m) => assert!(m.contains("candados"), "{m}"),
        otra => panic!("sin candados-ok no rechazó: {otra:?}"),
    }
    assert!(filas(&c).is_empty(), "{:?}", filas(&c));
    // Con el flag, encola y el motivo queda en el recibo del head.
    let Salida::Encolado(id) = encolar_con_candados(&c, &f, &GitCli, Some(MOTIVO)) else {
        panic!("con candados-ok no encoló")
    };
    assert_eq!(fila(&c, &id).estado, "encolado");
    assert_eq!(
        candados_ok_vigente(&c.root, 7, None, Some(&c.head))
            .unwrap()
            .as_deref(),
        Some(MOTIVO),
        "la autorización no quedó en el recibo del head"
    );
    // La fila desaparece (en el incidente la retiró el veto): la
    // autorización no depende de ella.
    let root = c.root.to_string_lossy().to_string();
    relay_gate::cola_io::withdraw(&c.gestion, Some(&root), "T-1").unwrap();
    assert!(
        filas(&c).iter().all(|f| f.estado != "encolado"),
        "{:?}",
        filas(&c)
    );
    let posterior = encolar_con_candados(&c, &f, &GitCli, None);
    assert!(
        matches!(posterior, Salida::Encolado(_)),
        "el mergear posterior perdió la autorización: {posterior:?}"
    );
}

/// CANDADOS-UNA-VEZ (a): `aprobar --candados-ok` and `mergear` run over the
/// same head at once: the seal lands while the precheck runs, so the candados
/// rejection is not emitted, the merge queues with the motive and no
/// `[bloqueo]` goes out.
#[test]
fn el_sello_que_llega_durante_el_prechequeo_encola_en_vez_de_rechazar() {
    let c = caso();
    // La firma ya está; el sello, todavía no.
    firmar_directo(&c);
    let f = FakeGitHub::default();
    let hacer = || {
        let _ = firmar(&c, Some(MOTIVO));
    };
    let git = SellaEnMedio {
        disparo: "diff --unified=3",
        hecho: std::cell::Cell::new(false),
        hacer: &hacer,
    };
    let s = encolar_con(&c, &f, &git);
    let Salida::Encolado(id) = s else {
        panic!("el sello llegó en la misma pasada y el merge no encoló: {s:?}")
    };
    assert_eq!(
        fila(&c, &id)
            .resto
            .get("candados_ok")
            .and_then(Value::as_str),
        Some(MOTIVO),
        "la fila lleva el sello que llegó"
    );
}

/// CANDADOS-UNA-VEZ (b): a `candados_ok` seal covers deleted assertions only.
/// A head that also violates the test types is returned even with the seal,
/// never enqueued.
#[test]
fn el_sello_no_cubre_una_violacion_de_tipos_de_test() {
    let mut c = caso();
    // The head keeps the deleted asserts and adds a test name with an incident
    // id: D-334 rule 2, which no seal covers.
    c._repo
        .write(
            "tests/test_x.py",
            "def test_x():\n    pass\n\ndef test_M-452():\n    pass\n",
        )
        .unwrap();
    let head = c._repo.commit("tipos").unwrap();
    c.head = head;
    crate::recibo_tipado::escribir(
        &c.root,
        &json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": c.head,
                "project": c.project, "commit": "c1"}),
    );
    firmar_directo(&c);
    let hechos = drenar(&c);
    let [(7, Veredicto::Procede(Resultado::Rechazado(motivo)))] = hechos.as_slice() else {
        panic!("{hechos:?}");
    };
    assert!(motivo.contains("test-types"), "{motivo}");
    assert!(filas(&c).is_empty(), "{:?}", filas(&c));
}

#[test]
fn aprobar_con_candados_ok_sobre_base_preexistente_encola_con_el_motivo() {
    let c = caso();
    // Produccion: la base ya existe con el recibo proyectado antes de firmar.
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_log::importar(&mut base, &c.root).unwrap();
    drop(base);

    let fila_firma = firmar(&c, Some(MOTIVO));
    assert_eq!(
        fila_firma["merge_auto"], "drenador-despertado",
        "{fila_firma}"
    );
    let id = encolado(&c);
    assert_eq!(
        fila(&c, &id)
            .resto
            .get("candados_ok")
            .and_then(Value::as_str),
        Some(MOTIVO)
    );
    assert_eq!(
        candados_ok_vigente(&c.root, 7, None, Some(&c.head))
            .unwrap()
            .as_deref(),
        Some(MOTIVO)
    );
}

#[test]
fn un_head_firmado_sin_sello_es_rechazado_por_el_drenador_por_borrados() {
    let c = caso();
    firmar_directo(&c);
    let hechos = drenar(&c);
    let [(7, Veredicto::Procede(Resultado::Rechazado(motivo)))] = hechos.as_slice() else {
        panic!("{hechos:?}");
    };
    assert!(motivo.contains("candados: el PR borra"), "{motivo}");
    assert!(filas(&c).is_empty(), "{:?}", filas(&c));
    // Sin sello, la lectura vigente no inventa autorizacion.
    assert_eq!(
        candados_ok_vigente(&c.root, 7, None, Some(&c.head)).unwrap(),
        None
    );
}

#[test]
fn aprobar_sobre_una_espera_no_escribe_la_cola() {
    let c = caso();
    // La firma se registra; quien mueve la cola es el drenador.
    let previa: Entrada = serde_json::from_value(json!({
        "id": "G-1", "seq": 1, "proyecto": "app", "project": c.project,
        "sha": c.head, "head": c.head, "pr": 7, "tipo": "merge",
        "etapa": "merge", "clase": "mejora", "ticket": "T-1",
        "quien": "PM-x", "estado": "espera", "encolado_ts": 1_700_000_000.0,
        "reintentos": 0, "veredicto": null,
        "espera": "main", "motivo": "espera: main", "candados_ok": null,
    }))
    .unwrap();
    relay_gate::cola_io::escribir(&c.gestion, &[previa]).unwrap();

    let fila_firma = firmar(&c, Some(MOTIVO));
    assert_eq!(
        fila_firma["merge_auto"], "drenador-despertado",
        "{fila_firma}"
    );
    let filas = filas(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].id, "G-1");
    assert_eq!(filas[0].estado, "espera");
    assert!(
        filas[0]
            .resto
            .get("candados_ok")
            .and_then(Value::as_str)
            .is_none(),
        "{:?}",
        filas[0]
    );
}

#[test]
fn una_espera_por_otro_motivo_no_se_reencola() {
    let c = caso();
    let previa: Entrada = serde_json::from_value(json!({
        "id": "G-1", "seq": 1, "proyecto": "app", "project": c.project,
        "sha": c.head, "head": c.head, "pr": 7, "tipo": "merge",
        "etapa": "merge", "clase": "mejora", "ticket": "T-1",
        "quien": "PM-x", "estado": "espera", "encolado_ts": 1_700_000_000.0,
        "reintentos": 0, "veredicto": null,
        "espera": "main", "motivo": "espera: main",
    }))
    .unwrap();
    relay_gate::cola_io::escribir(&c.gestion, &[previa]).unwrap();
    firmar_directo(&c);
    assert!(drenar(&c).is_empty());
    let filas = filas(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].id, "G-1");
    assert_eq!(filas[0].estado, "espera");
}

/// CANDADOS-POR-LENTE (a): the reviewers' seal is the same receipt seal
/// `aprobar` writes, so the merge queues on it exactly like on a person's
/// motive.
#[test]
fn el_sello_de_los_revisores_encola_el_merge() {
    let c = caso();
    firmar_directo(&c);
    relay_engine::sello_candados::sellar(
        &c.root,
        7,
        &c.head,
        MOTIVO,
        None,
        Some(relay_engine::sello_candados::POR_REVISORES),
        "revisores",
    )
    .unwrap();
    let r = relay_log::receipt_at(&c.root, "T-1").expect("recibo");
    assert_eq!(r["candados_ok"], json!(MOTIVO));
    assert_eq!(r["candados_ok_head"], json!(c.head));
    assert_eq!(r["candados_ok_por"], json!("reviewers"));
    let id = encolado(&c);
    assert_eq!(
        fila(&c, &id)
            .resto
            .get("candados_ok")
            .and_then(Value::as_str),
        Some(MOTIVO)
    );
}

/// CANDADOS-POR-LENTE (d): the reviewers' seal is inherited over the same
/// merged tree, like the signature: a clean sync with main keeps it.
#[test]
fn el_sello_de_los_revisores_se_hereda_por_la_misma_fusion() {
    let c = caso();
    // main advances on another file and the PR brings it in cleanly.
    let base_main = c
        ._repo
        .git(&["rev-parse", "refs/remotes/origin/main"])
        .unwrap();
    c._repo
        .git(&["checkout", "-q", "--detach", &base_main])
        .unwrap();
    std::fs::write(c.project.join("otro.txt"), "main\n").unwrap();
    c._repo.git(&["add", "."]).unwrap();
    c._repo.git(&["commit", "-qm", "main avanza"]).unwrap();
    let nuevo_main = c._repo.git(&["rev-parse", "HEAD"]).unwrap();
    c._repo
        .git(&["update-ref", "refs/remotes/origin/main", &nuevo_main])
        .unwrap();
    c._repo
        .git(&["checkout", "-q", "--detach", &c.head])
        .unwrap();
    c._repo
        .git(&["merge", "-q", "-m", "sync con main", &nuevo_main])
        .unwrap();
    let synced = c._repo.git(&["rev-parse", "HEAD"]).unwrap();
    assert_ne!(synced, c.head);
    crate::recibo_tipado::escribir(
        &c.root,
        &json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": synced,
                "project": c.project, "commit": "c1"}),
    );
    // The seal names the old head; the reader inherits it over the sync.
    relay_engine::sello_candados::sellar(
        &c.root,
        7,
        &c.head,
        MOTIVO,
        None,
        Some(relay_engine::sello_candados::POR_REVISORES),
        "revisores",
    )
    .unwrap();
    assert_eq!(
        candados_ok_vigente(&c.root, 7, None, Some(&synced))
            .unwrap()
            .as_deref(),
        Some(MOTIVO),
        "el sello se hereda por la misma fusión"
    );
}

/// APROBAR-VE-CANDADOS (points 1-2): signing a PR that deletes assertions
/// without a motive fails before anything is recorded -- no `Approved`
/// event and no drainer sweep to wake -- naming each deleted line with
/// its file and the full retry command.
#[test]
fn aprobar_sin_motivo_no_firma_el_pr_que_borra_asserts() {
    let c = caso();
    let e = firmar_en(&c, &c.head, None).unwrap_err();
    assert!(e.contains("candados: el PR borra"), "{e}");
    assert!(e.contains("tests/test_x.py: assert uno"), "{e}");
    assert!(e.contains("tests/test_x.py: assert dos"), "{e}");
    assert!(e.contains("tests/test_x.py: assert tres"), "{e}");
    // The retry command quotes the root shell-style: a backslash in
    // it (every Windows path) comes out doubled.
    let root_citado = c.root.display().to_string().replace('\\', "\\\\");
    assert!(
        e.contains(&format!(
            "relay dev_worktree aprobar \"{root_citado}\" --pr 7 --sha {} --candados-ok \"<motivo>\"",
            c.head
        )),
        "{e}"
    );
    assert_eq!(eventos_aprobada(&c), 0, "ninguna firma registrada: {e}");
    assert!(filas(&c).is_empty(), "{:?}", filas(&c));
    assert!(
        drenar(&c)
            .iter()
            .all(|(_, v)| !matches!(v, Veredicto::Procede(Resultado::Encolado(_)))),
        "el drenador no encola nada sin la firma"
    );
}

/// APROBAR-VE-CANDADOS (point 1): an authorization already in force for
/// this head signs without asking for the motive again.
#[test]
fn aprobar_con_la_autorizacion_vigente_firma_sin_repetir_el_motivo() {
    let c = caso();
    relay_engine::sello_candados::sellar(&c.root, 7, &c.head, MOTIVO, None, None, "test").unwrap();
    let fila = firmar(&c, None);
    assert_eq!(fila["pr"], json!(7));
    assert_eq!(fila["sha"], json!(c.head));
    assert_eq!(eventos_aprobada(&c), 1, "{fila}");
}

/// APROBAR-VE-CANDADOS (point 4): a git failure signs nothing and names
/// the failure.
#[test]
fn aprobar_con_un_fallo_de_git_no_firma_y_lo_dice() {
    let c = caso();
    let desconocido = "c".repeat(40);
    let e = firmar_en(&c, &desconocido, None).unwrap_err();
    assert!(e.contains("candados: fallo de git"), "{e}");
    assert!(e.contains("rev-parse"), "{e}");
    assert!(e.contains(&desconocido), "{e}");
    assert_eq!(eventos_aprobada(&c), 0, "ninguna firma registrada: {e}");
}

/// APROBAR-VE-CANDADOS (point 3): test-type violations fail signing with
/// their own text even when a motive is given; no motive covers them.
#[test]
fn aprobar_con_violacion_de_tipos_falla_con_ese_texto_aun_con_motivo() {
    let mut c = caso();
    c._repo
        .write(
            "tests/test_x.py",
            "def test_x():\n    pass\n\ndef test_M-452():\n    pass\n",
        )
        .unwrap();
    let head = c._repo.commit("tipos").unwrap();
    c.head = head;
    crate::recibo_tipado::escribir(
        &c.root,
        &json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": c.head,
                "project": c.project, "commit": "c1"}),
    );
    let e = firmar_en(&c, &c.head, Some(MOTIVO)).unwrap_err();
    assert!(e.contains("test-types"), "{e}");
    assert_eq!(eventos_aprobada(&c), 0, "ninguna firma registrada: {e}");
}
