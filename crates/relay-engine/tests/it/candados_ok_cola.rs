//! CANDADOS-OK-A-COLA: the `--candados-ok` motive stamped by `aprobar`
//! reaches the automatic merge queue row (and its chain), over the same
//! head and the same pedidos. A PR that deletes assertions queues only
//! with the motive; without it the auto-merge refuses as always.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::Repo;
use relay_engine::aprobar::{aprobar, Aprobacion};
use relay_engine::firmante::{Firmante, Sistema};
use relay_engine::merge_auto::{encolar_listas, Resultado, Veredicto};
use relay_engine::merge_encolar::{candados_ok_vigente, encolar_merge, Encargo, Salida};
use relay_engine::merge_previo::Previo;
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
        sha: &c.head,
        nota: None,
        candados_ok,
        sin_preview: false,
        buzon: "claude",
        firmante: &f,
        git: &GitCli,
        forja: &forja,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap()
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
    encolar_merge(&Encargo {
        previo: Previo {
            project: &c.project,
            root: &c.root,
            gestion: &c.gestion,
            pr: 7,
            head: Some(&c.head),
            candados_ok: None,
            merge_auto: false,
            git: &GitCli,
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

#[test]
fn aprobar_con_candados_ok_encola_el_merge_automatico_con_el_motivo() {
    let c = caso();
    // El PR realmente borra asserts contra origin/main.
    let sin_motivo =
        relay_gate::borrados::revisar(&GitCli, &c.project, &c.head, None, "tests/*").unwrap();
    assert!(
        matches!(sin_motivo, relay_gate::borrados::Salida::Rechazo(_)),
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
fn aprobar_sin_candados_ok_rechaza_el_merge_automatico_por_borrados() {
    let c = caso();
    let fila_firma = firmar(&c, None);
    assert_eq!(
        fila_firma["merge_auto"], "drenador-despertado",
        "{fila_firma}"
    );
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
    let _ = GitCli.correr(&c.project, &["rev-parse", "HEAD"]).unwrap();
}

#[test]
fn aprobar_sobre_una_espera_de_firma_no_escribe_la_cola() {
    let c = caso();
    // La firma se registra; quien mueve la cola es el drenador.
    let previa: Entrada = serde_json::from_value(json!({
        "id": "G-1", "seq": 1, "proyecto": "app", "project": c.project,
        "sha": c.head, "head": c.head, "pr": 7, "tipo": "merge",
        "etapa": "merge", "clase": "mejora", "ticket": "T-1",
        "quien": "PM-x", "estado": "espera", "encolado_ts": 1_700_000_000.0,
        "reintentos": 0, "veredicto": null,
        "espera": "firma", "motivo": "espera: firma", "candados_ok": null,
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
fn la_fila_reencolada_tras_la_firma_lleva_el_motivo_sellado() {
    let c = caso();
    // Una fila previa esperando la firma, encolada sin motivo (el sello
    // aun no existia): al firmar con --candados-ok, el barrido del drenador
    // la reencola y la fila nueva lleva el motivo sellado.
    let receta = format!(
        "faltan aprobaciones tecnica para PR #7 sobre HEAD {}; registra con: \
         relay dev_worktree aprobar {} --pr 7 --sha {}",
        &c.head[..12],
        c.root.display(),
        c.head
    );
    let previa: Entrada = serde_json::from_value(json!({
        "id": "G-1", "seq": 1, "proyecto": "app", "project": c.project,
        "sha": c.head, "head": c.head, "pr": 7, "tipo": "merge",
        "etapa": "merge", "clase": "mejora", "ticket": "T-1",
        "quien": "PM-x", "estado": "espera", "encolado_ts": 1_700_000_000.0,
        "reintentos": 0, "veredicto": null,
        "espera": "firma", "motivo": "espera: firma", "detalle": receta,
        "candados_ok": null,
    }))
    .unwrap();
    relay_gate::cola_io::escribir(&c.gestion, &[previa]).unwrap();

    let fila_firma = firmar(&c, Some(MOTIVO));
    assert_eq!(
        fila_firma["merge_auto"], "drenador-despertado",
        "{fila_firma}"
    );
    let id = encolado(&c);
    let reencolada = fila(&c, &id);
    assert_eq!(reencolada.estado, "encolado");
    assert_eq!(
        reencolada.resto.get("candados_ok").and_then(Value::as_str),
        Some(MOTIVO),
        "{reencolada:?}"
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
    let _ = firmar(&c, None);
    assert!(drenar(&c).is_empty());
    let filas = filas(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].id, "G-1");
    assert_eq!(filas[0].estado, "espera");
}

#[test]
fn la_fila_viva_recibe_el_motivo_sellado_en_el_barrido() {
    let c = caso();
    // Una fila viva (encolada) sin motivo: la firma con --candados-ok debe
    // sellarla antes de que corra, o la cadena la rechaza por candados y la
    // deja roja para siempre.
    let previa: Entrada = serde_json::from_value(json!({
        "id": "G-1", "seq": 1, "proyecto": "app", "project": c.project,
        "sha": c.head, "head": c.head, "pr": 7, "tipo": "merge",
        "etapa": "merge", "clase": "mejora", "ticket": "T-1",
        "quien": "PM-x", "estado": "encolado", "encolado_ts": 1_700_000_000.0,
        "reintentos": 0, "veredicto": null, "candados_ok": null,
    }))
    .unwrap();
    relay_gate::cola_io::escribir(&c.gestion, &[previa]).unwrap();

    let _ = firmar(&c, Some(MOTIVO));
    assert!(drenar(&c).is_empty());
    let filas = filas(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].id, "G-1");
    assert_eq!(filas[0].estado, "encolado");
    assert_eq!(
        filas[0].resto.get("candados_ok").and_then(Value::as_str),
        Some(MOTIVO),
        "{:?}",
        filas[0]
    );
}

#[test]
fn una_fila_corriendo_que_falla_por_firma_se_reencola_en_el_barrido() {
    let c = caso();
    // La firma llega mientras la fila corre y ya dejó veredicto rojo por
    // falta de firma: el barrido la reencola en el acto (falla_ahora) en vez
    // de saltarla por viva y perder el evento al avanzar el cursor.
    let receta = format!(
        "faltan aprobaciones tecnica para PR #7 sobre HEAD {}; registra con: \
         relay dev_worktree aprobar {} --pr 7 --sha {}",
        &c.head[..12],
        c.root.display(),
        c.head
    );
    let previa: Entrada = serde_json::from_value(json!({
        "id": "G-1", "seq": 1, "proyecto": "app", "project": c.project,
        "sha": c.head, "head": c.head, "pr": 7, "tipo": "merge",
        "etapa": "merge", "clase": "mejora", "ticket": "T-1",
        "quien": "PM-x", "estado": "corriendo", "encolado_ts": 1_700_000_000.0,
        "inicio_ts": 1_700_000_100.0, "reintentos": 0, "candados_ok": null,
        "veredicto": {"estado": "rojo", "detalle": receta, "ts": 1_700_000_200.0},
    }))
    .unwrap();
    relay_gate::cola_io::escribir(&c.gestion, &[previa]).unwrap();

    let _ = firmar(&c, Some(MOTIVO));
    let hechos = drenar(&c);
    let [(7, Veredicto::Procede(Resultado::Encolado(id)))] = hechos.as_slice() else {
        panic!("{hechos:?}");
    };
    let filas = filas(&c);
    assert_eq!(filas.len(), 2, "{filas:?}");
    let vieja = fila(&c, "G-1");
    assert_eq!(
        vieja.resto.get("reencolado_firma"),
        Some(&Value::from(id.clone())),
        "{vieja:?}"
    );
    let nueva = fila(&c, id);
    assert_eq!(nueva.estado, "encolado");
    assert_eq!(
        nueva.resto.get("candados_ok").and_then(Value::as_str),
        Some(MOTIVO),
        "{nueva:?}"
    );
}

/// CANDADOS-POR-LENTE (a): the reviewers' seal is the same receipt seal
/// `aprobar` writes, so the merge queues on it exactly like on a person's
/// motive.
#[test]
fn el_sello_de_los_revisores_encola_el_merge() {
    let c = caso();
    let _ = firmar(&c, None);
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
