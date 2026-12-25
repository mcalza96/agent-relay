//! Queueing a merge natively (`merge_encolar`). Replaces the Python tests of
//! `encolar_merge`, `candados_ok_vigente` and `focus.clase_ticket`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::{Builder, Repo};
use relay_engine::merge_previo::Previo;
use relay_engine_base::firma_ops::candados_ok_vigente;
use relay_engine_entrega::merge_auto::{encolar_listas, Resultado, Veredicto};
use relay_engine_entrega::merge_encolar::{clase_ticket, encolar_merge, Encargo, Salida};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn firmantes() -> Vec<String> {
    vec!["PO".into(), "claude".into()]
}

#[test]
fn only_a_validated_bug_header_is_a_bug() {
    let f = firmantes();
    let valido = "# T\n\n**clase:** bug\n**clase-validada:** claude\n\ncuerpo";
    assert_eq!(clase_ticket(Some(valido), &f), "bug");
    let sin_validar = "# T\n\nclase: bug\n\ncuerpo";
    assert_eq!(clase_ticket(Some(sin_validar), &f), "mejora");
    let ajeno = "# T\n\nclase: bug\nclase-validada: PM-x\n";
    assert_eq!(clase_ticket(Some(ajeno), &f), "mejora");
    let repetida = "# T\n\nclase: bug\nclase: bug\nclase-validada: claude\n";
    assert_eq!(clase_ticket(Some(repetida), &f), "mejora");
    let tras_titulo = "# T\n\n## Contexto\nclase: bug\nclase-validada: claude\n";
    assert_eq!(clase_ticket(Some(tras_titulo), &f), "mejora");
    assert_eq!(clase_ticket(None, &f), "mejora");
}

struct Caso {
    _repo: Repo,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

fn caso() -> Caso {
    let repo = Repo::with(Builder::new().config("ui = false\n").file("a.txt", "uno\n")).unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    let main = repo.head().to_string();
    repo.git(&["update-ref", "refs/remotes/origin/main", main.as_str()])
        .unwrap();
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    repo.git(&["commit", "-qam", "pr"]).unwrap();
    let head = repo.git(&["rev-parse", "HEAD"]).unwrap();
    Caso {
        _repo: repo,
        gestion,
        root,
        project,
        head,
    }
}

fn recibo(c: &Caso, extra: serde_json::Value) {
    let mut d = json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": c.head,
                       "project": c.project, "commit": "c1", "pm": "PM-x", "preview": ""});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), d.to_string()).unwrap();
}

#[test]
fn the_registered_lock_authorization_holds_only_over_its_head() {
    let c = caso();
    recibo(
        &c,
        json!({"candados_ok": "reemplazo real", "candados_ok_head": c.head}),
    );
    let vigente = candados_ok_vigente(&c.root, 7, None, Some(&c.head)).unwrap();
    assert_eq!(vigente.as_deref(), Some("reemplazo real"));
    assert_eq!(
        candados_ok_vigente(&c.root, 7, None, Some("otro")).unwrap(),
        None
    );
    let explicita = candados_ok_vigente(&c.root, 7, Some("ya"), Some("otro")).unwrap();
    assert_eq!(explicita.as_deref(), Some("ya"));
}

fn encargo<'a>(c: &'a Caso, f: &'a FakeGitHub) -> Encargo<'a> {
    Encargo {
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
    }
}

/// PRECHEQUEO-UNICO (b): a clean sync with main keeps the signature and the
/// `candados_ok` seal: both inherit over the same merged tree.
#[test]
fn a_clean_sync_with_main_keeps_the_signature_and_the_locks() {
    use relay_engine::firma_nativa::{juzgar, Juicio};
    let c = caso_firma();
    // The signature on the head as it stands, in the one source.
    crate::recibo_tipado::aprobar(
        &c.root,
        7,
        &c.head,
        relay_core::evento::ApprovalSource::Supervisor,
        "tecnica",
        None,
    );
    // main advances on another file, from the base (the PR's own branch tip
    // is not main).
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
    // The PR brings main in: a clean sync (merge commit).
    c._repo
        .git(&["checkout", "-q", "--detach", &c.head])
        .unwrap();
    c._repo
        .git(&["merge", "-q", "-m", "sync con main", &nuevo_main])
        .unwrap();
    let synced = c._repo.git(&["rev-parse", "HEAD"]).unwrap();
    assert_ne!(synced, c.head);
    // Re-registered on the synced head, carrying the seal of the old one.
    crate::recibo_tipado::escribir(
        &c.root,
        &json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": synced,
                "project": c.project, "commit": "c1",
                "candados_ok": "M-1: asserts movidos", "candados_ok_head": c.head}),
    );
    // An exact PM approval on the synced head must not hide the inherited
    // supervisor one: the strongest source wins (in a zone only it counts).
    crate::recibo_tipado::aprobar(
        &c.root,
        7,
        &synced,
        relay_core::evento::ApprovalSource::Pm,
        "PM-x",
        None,
    );
    let juicio = Juicio {
        project: &c.project,
        root: &c.root,
        pr: 7,
        sha: &synced,
        git: &GitCli,
    };
    let usada = juzgar(&juicio)
        .unwrap_or_else(|e| panic!("la firma se hereda: {e}"))
        .unwrap_or_else(|| panic!("la firma se hereda"));
    assert_eq!(usada.head, c.head);
    assert_eq!(usada.source, relay_core::evento::ApprovalSource::Supervisor);
    assert!(usada.heredada, "{usada:?}");
    assert_eq!(
        candados_ok_vigente(&c.root, 7, None, Some(&synced))
            .unwrap()
            .as_deref(),
        Some("M-1: asserts movidos"),
        "el sello se hereda por la misma fusión"
    );
}

/// APROBAR-FUERA-DE-ZONA (a): outside the `[firma]` zones `aprobar` records
/// the supervisor's approval anyway (the zone rule decides only *when* it is
/// required), and the drainer's single decision queues the merge.
#[test]
fn aprobar_outside_the_zones_records_the_approval_and_the_sweep_queues() {
    let c = caso_firma_con_zonas("[\"docs/**\"]");
    let fila = firmar(&c, &c.head).unwrap();
    assert_eq!(fila["merge_auto"], "drenador-despertado", "{fila}");
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let aprobadas = relay_log::aprobaciones(&base).unwrap();
    assert_eq!(aprobadas.len(), 1, "{aprobadas:?}");
    assert_eq!(aprobadas[0]["source"], "supervisor", "{aprobadas:?}");
    drop(base);
    let hechos = encolar_listas(
        &c.root,
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap();
    assert!(
        matches!(
            hechos.as_slice(),
            [(7, Veredicto::Procede(Resultado::Encolado(_)))]
        ),
        "{hechos:?}"
    );
}

/// APROBAR-FUERA-DE-ZONA (b): outside the zones, a PR with neither `aprobar`
/// nor a reviewer decision still waits for the approval and queues nothing.
#[test]
fn outside_the_zones_without_an_approval_the_merge_waits() {
    let c = caso_firma_con_zonas("[\"docs/**\"]");
    let f = FakeGitHub::default();
    let s = encolar_merge(&Encargo {
        previo: Previo {
            project: &c.project,
            root: &c.root,
            gestion: &c.gestion,
            pr: 7,
            head: Some(&c.head),
            candados_ok: None,
            merge_auto: true,
            git: &GitCli,
            forja: &f,
        },
        ticket: Some("T-1"),
        pm: Some("PM-x"),
        request_id: Some("T-1"),
        sin_rojo: None,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    assert!(
        matches!(s, Salida::Pendiente(ref m) if m.starts_with("faltan aprobaciones")),
        "{s:?}"
    );
    assert!(filas_cola(&c).is_empty(), "a wait writes no queue row");
}

#[test]
fn an_unsigned_merge_is_refused_and_queues_nothing() {
    let c = caso();
    recibo(&c, json!({}));
    let f = FakeGitHub::default();
    let s = encolar_merge(&encargo(&c, &f)).unwrap();
    assert!(matches!(s, Salida::Rechazado(_)), "{s:?}");
    assert!(relay_gate::cola_io::leer(&c.gestion).unwrap().is_empty());
}

#[test]
fn a_signed_merge_queues_one_merge_row_with_its_origin() {
    let c = caso();
    recibo(&c, json!({}));
    crate::recibo_tipado::aprobar(
        &c.root,
        7,
        &c.head,
        relay_core::evento::ApprovalSource::Supervisor,
        "tecnica",
        None,
    );
    let f = FakeGitHub::default();
    let s = encolar_merge(&encargo(&c, &f)).unwrap();
    let Salida::Encolado(id) = s else {
        panic!("{s:?}")
    };
    let filas = relay_gate::cola_io::leer(&c.gestion).unwrap();
    let fila = filas.iter().find(|f| f.id == id).unwrap();
    assert_eq!(fila.tipo, "merge");
    assert_eq!(fila.pr, Some(7));
    assert_eq!(fila.clase.as_deref(), Some("mejora"));
    assert_eq!(fila.resto["origen"], json!({"request_id": "T-1", "pr": 7}));
}

// ---------------------------------------------------------------------------
// FIRMA-REENCOLA-MERGE: una firma posterior a un merge rojo por «falta de
// firma» lo vuelve a encolar; una fila viva no se reporta como encolada y
// un rojo por otro motivo no cambia.
// ---------------------------------------------------------------------------

use relay_engine_base::firmante::{Firmante, Sistema};
use relay_engine_entrega::aprobar::{aprobar, Aprobacion};
use std::collections::HashMap;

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

struct CasoFirma {
    _repo: Repo,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

fn caso_firma() -> CasoFirma {
    caso_firma_con_zonas("[\"a.txt\"]")
}

fn caso_firma_con_zonas(zonas: &str) -> CasoFirma {
    let mut repo = Repo::new().unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    // Sin UI pero con zona protegida: la firma tecnica es exigible y el
    // juicio es determinista (no depende de globs ni del ticket).
    repo.write(
        ".agent-relay/proyecto.toml",
        &format!(
            "gestion = '{}'\nui = false\n[firma]\nzonas = {zonas}\n",
            gestion.display()
        ),
    )
    .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    repo.commit("base").unwrap();
    let main = repo.head().to_string();
    repo.git(&["update-ref", "refs/remotes/origin/main", main.as_str()])
        .unwrap();
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    repo.git(&["commit", "-qam", "pr"]).unwrap();
    let head = repo.git(&["rev-parse", "HEAD"]).unwrap();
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
    CasoFirma {
        _repo: repo,
        gestion,
        root,
        project,
        head,
    }
}

fn firmar(c: &CasoFirma, sha: &str) -> Result<Value, String> {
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
        candados_ok: None,
        borrado_ok: None,
        ventana_away: false,
        sin_preview: false,
        buzon: "claude",
        firmante: &f,
        git: &GitCli,
        forja: &forja,
        relay: Path::new("/no/existe/bin/relay"),
        sin_revisores: None,
    })
}

fn filas_cola(c: &CasoFirma) -> Vec<relay_gate::cola::Entrada> {
    relay_gate::cola_io::leer(&c.gestion).unwrap()
}

/// PUNTO-UNICO-MERGE (c): inside a `[firma]` zone only the supervisor or
/// the owner approve. The PM's `ok` alone waits (quietly in the drainer)
/// and writes no row; the PO's signature then queues it.
#[test]
fn in_a_zone_a_pm_approval_waits_and_the_pos_signature_queues() {
    let c = caso_firma();
    crate::recibo_tipado::escribir(
        &c.root,
        &json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": c.head,
                "project": c.project, "commit": "c1",
                "revision": {"veredicto": "ok", "commit": c.head, "por": "PM-x"}}),
    );
    let f = FakeGitHub::default();
    let encargo = Encargo {
        previo: Previo {
            project: &c.project,
            root: &c.root,
            gestion: &c.gestion,
            pr: 7,
            head: Some(&c.head),
            candados_ok: None,
            merge_auto: true,
            git: &GitCli,
            forja: &f,
        },
        ticket: Some("T-1"),
        pm: Some("PM-x"),
        request_id: Some("T-1"),
        sin_rojo: None,
        relay: Path::new("/no/existe/bin/relay"),
    };
    let s = encolar_merge(&encargo).unwrap();
    assert!(
        matches!(s, Salida::Pendiente(ref m) if m.starts_with("faltan aprobaciones") && m.contains("dev_worktree aprobar")),
        "{s:?}"
    );
    assert!(filas_cola(&c).is_empty(), "a wait writes no queue row");
    firmar(&c, &c.head).unwrap();
    let s = encolar_merge(&encargo).unwrap();
    assert!(matches!(s, Salida::Encolado(_)), "{s:?}");
}

/// Una fila de merge en el estado dado para el head del caso.
fn escribir_fila(c: &CasoFirma, id: &str, seq: u64, estado: &str, extra: Value) {
    let mut fila = json!({
        "id": id, "seq": seq, "proyecto": "app", "project": c.project,
        "sha": c.head, "head": c.head, "pr": 7, "tipo": "merge",
        "etapa": "merge", "clase": "mejora", "ticket": "T-1",
        "quien": "PM-x", "estado": estado, "encolado_ts": 1_700_000_000.0,
        "reintentos": 0, "veredicto": null,
    });
    for (k, v) in extra.as_object().unwrap() {
        fila[k] = v.clone();
    }
    let fila: relay_gate::cola::Entrada = serde_json::from_value(fila).unwrap();
    relay_gate::cola_io::escribir(&c.gestion, &[fila]).unwrap();
}

/// FLUJO-COLA-AL-MOTOR: aprobar wakes the drainer; the sweep enqueues.
fn firmar_y_drenar(c: &CasoFirma) -> String {
    let fila = firmar(c, &c.head).unwrap();
    assert_eq!(fila["merge_auto"], "drenador-despertado", "{fila}");
    let hechos = relay_engine_entrega::merge_auto::encolar_listas(
        &c.root,
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap();
    match hechos.as_slice() {
        [(
            7,
            relay_engine_entrega::merge_auto::Veredicto::Procede(
                relay_engine_entrega::merge_auto::Resultado::Encolado(id),
            ),
        )] => id.clone(),
        otro => panic!("{otro:?}"),
    }
}

/// APROBAR-FUERA-DE-ZONA (agregado 5): an error of the sweep is recorded as
/// a fact of the order, so the next sweep retries the PR instead of losing
/// it when the cursor advances.
#[test]
fn a_failed_sweep_records_the_failure_and_the_next_one_retries() {
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::{NumeroPr, PedidoId, Sha};
    let c = caso_firma();
    firmar(&c, &c.head).unwrap();
    // A second delivered order of the same PR at another head: the PR has no
    // one registered head, so the sweep cannot decide it.
    let otro = "c".repeat(40);
    crate::recibo_tipado::escribir(
        &c.root,
        &json!({"id": "T-2", "pr": 7, "status": "delivered", "pr_head": otro,
                "project": c.project, "commit": "c2"}),
    );
    let hechos = encolar_listas(
        &c.root,
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap();
    assert!(hechos.is_empty(), "the failed PR is skipped: {hechos:?}");
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    let fallos: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE tipo = 'merge.auto_fallo' AND pedido = ?1",
            ["T-1"],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(fallos, 1, "the failure is a fact of the order");
    // The disagreement is fixed: both orders now stand at the same head,
    // and the second one is signed too (the queue only takes approved heads).
    for (n, evento) in [
        Evento::PrAbierta {
            pedido: PedidoId::nuevo("T-2").unwrap(),
            pr: NumeroPr::nuevo(7).unwrap(),
            head: Sha::nuevo(&c.head).unwrap(),
            actor: Actor::nuevo("test").unwrap(),
            en: Instante::nuevo("2026-12-19T00:00:00Z").unwrap(),
        },
        Evento::Approved {
            pedido: PedidoId::nuevo("T-2").unwrap(),
            head: Sha::nuevo(&c.head).unwrap(),
            source: relay_core::evento::ApprovalSource::Supervisor,
            actor: Actor::nuevo("test").unwrap(),
            en: Instante::nuevo("2026-12-19T00:00:00Z").unwrap(),
            harness: None,
            sesion: None,
            nota: None,
            sin_revisores: None,
        },
    ]
    .into_iter()
    .enumerate()
    {
        relay_log::registrar(
            &mut base,
            &evento,
            relay_log::Origen::numerado(format!("test/t2-{n}")),
            None,
        )
        .unwrap();
    }
    drop(base);
    let hechos = encolar_listas(
        &c.root,
        &GitCli,
        &FakeGitHub::default(),
        Path::new("/no/existe/bin/relay"),
    )
    .unwrap();
    assert!(
        matches!(
            hechos.as_slice(),
            [(7, Veredicto::Procede(Resultado::Encolado(_)))]
        ),
        "the recorded failure brings the PR back: {hechos:?}"
    );
}

fn receta_falta_firma(c: &CasoFirma) -> String {
    format!(
        "faltan aprobaciones tecnica para PR #7 sobre HEAD {}; registra con: \
         relay dev_worktree aprobar {} --pr 7 --sha {}",
        &c.head[..12],
        c.root.display(),
        c.head
    )
}

#[test]
fn firmar_con_fila_viva_encola_una_vez() {
    let c = caso_firma();
    assert_eq!(firmar_y_drenar(&c), "G-1");
    // La segunda firma (mismo head ya firmado) solo registra y despierta:
    // no escribe la cola, que ya tiene la fila viva.
    let segunda = firmar(&c, &c.head).unwrap();
    assert_eq!(segunda["merge_auto"], "drenador-despertado", "{segunda}");
    let filas = filas_cola(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].estado, "encolado");
}

#[test]
fn un_rojo_por_falta_de_firma_se_reencola_con_la_firma_de_ese_head() {
    let c = caso_firma();
    escribir_fila(
        &c,
        "G-1",
        1,
        "rojo",
        json!({"detalle": receta_falta_firma(&c)}),
    );
    assert_eq!(firmar_y_drenar(&c), "G-2");
    let filas = filas_cola(&c);
    assert_eq!(filas.len(), 2, "{filas:?}");
    let vieja = filas.iter().find(|f| f.id == "G-1").unwrap();
    assert_eq!(vieja.estado, "rojo");
    let reencolada = filas.iter().find(|f| f.id == "G-2").unwrap();
    assert_eq!(reencolada.estado, "encolado");
    assert_eq!(reencolada.pr, Some(7));
    assert_eq!(
        relay_gate::cola::head_de(reencolada).unwrap_or_default(),
        c.head
    );
    assert!(reencolada.resto.get("detalle").is_none(), "{reencolada:?}");
}

/// PUNTO-UNICO-MERGE: a merge finishing red for lack of signature writes no
/// wait row (`Decision::Wait` is no row), so the later approval is not
/// skipped as a live row: the sweep enqueues the PR.
#[test]
fn a_finish_red_for_the_signature_is_no_wait_and_the_approval_enqueues_it() {
    let c = caso_firma();
    escribir_fila(&c, "G-1", 1, "corriendo", json!({}));
    relay_gate::cola_io::record_verdict(&c.gestion, "G-1", "rojo", &receta_falta_firma(&c), 5.0)
        .unwrap();
    let hechos = relay_gate::paso::rescatar(&c.gestion, 6.0, "2030-01-01T00:00:00+00:00").unwrap();
    assert!(
        hechos.contains(&("G-1".to_string(), "rojo".to_string())),
        "{hechos:?}"
    );
    let filas = filas_cola(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert!(filas.iter().all(|f| f.estado != "espera"), "{filas:?}");
    // The approval wakes the drainer: the sweep enqueues it.
    assert_eq!(firmar_y_drenar(&c), "G-2");
}

#[test]
fn la_firma_de_otro_head_no_reencola() {
    let c = caso_firma();
    escribir_fila(
        &c,
        "G-1",
        1,
        "rojo",
        json!({"detalle": receta_falta_firma(&c)}),
    );
    // A real commit of this repo (main), but not the head the PR was
    // delivered with. A nonexistent SHA never gets here: APROBAR-VE-
    // CANDADOS now asks the lock judge first and a git failure on the
    // head stops the signing (covered in candados_ok_cola).
    let otro = c
        ._repo
        .git(&["rev-parse", "refs/remotes/origin/main"])
        .unwrap();
    // FUENTE-UNICA-S6: the signature is a machine transition bound to the
    // exact head (I3): signing another head fails instead of recording.
    let err = firmar(&c, &otro).unwrap_err();
    assert!(err.contains("no vale para este head"), "{err}");
    let filas = filas_cola(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].estado, "rojo");
    assert!(
        filas[0].resto.get("reencolado_firma").is_none(),
        "{filas:?}"
    );
}

#[test]
fn aprobar_no_toca_una_fila_roja_por_tests() {
    let c = caso_firma();
    let detalle = "rojo · tests fallidos: test_x";
    escribir_fila(&c, "G-1", 1, "rojo", json!({"detalle": detalle}));
    let fila = firmar(&c, &c.head).unwrap();
    // La firma solo registra y despierta: la cola la mueve el drenador.
    assert_eq!(fila["merge_auto"], "drenador-despertado", "{fila}");
    // La firma se guarda igual aunque la cola no se mueva.
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    assert_eq!(relay_log::firmas(&base).unwrap().len(), 1);
    let filas = filas_cola(&c);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].estado, "rojo");
}

// ---------------------------------------------------------------------------
// M-93380: the signature lands mid-run, after `aprobar` saw the row alive.
// The orphaned run fails for the signature: the rescue requeues at once
// instead of waiting for a wake-up that never comes.
// ---------------------------------------------------------------------------

/// A signature registered mid-run, then the run fails for it: the row goes
/// back to the queue at once, never to `espera: firma`.
#[test]
fn a_signature_landed_mid_run_requeues_at_rescue_instead_of_waiting() {
    let c = caso_firma();
    // The signature lands while the first row runs: `aprobar` sees the
    // live row and reports no `merge-encolado`.
    assert_eq!(firmar_y_drenar(&c), "G-1");
    let tomada = relay_gate::cola_io::claim(&c.gestion, 1, 0, false, 2_000_000_000)
        .unwrap()
        .expect("claimed G-1");
    assert_eq!(tomada.id, "G-1");
    // The run fails for the signature it started without.
    relay_gate::cola_io::record_verdict(
        &c.gestion,
        &tomada.id,
        "rojo",
        &receta_falta_firma(&c),
        5.0,
    )
    .unwrap();
    let hechos = relay_gate::paso::rescatar(&c.gestion, 6.0, "2030-01-01T00:00:00+00:00").unwrap();
    let filas = filas_cola(&c);
    assert_eq!(filas.len(), 2, "{filas:?}");
    let vieja = filas.iter().find(|f| f.id == "G-1").unwrap();
    assert_eq!(vieja.estado, "rojo");
    assert_eq!(
        vieja.resto.get("detalle").and_then(Value::as_str),
        Some(receta_falta_firma(&c).as_str()),
        "{vieja:?}"
    );
    let nueva = filas.iter().find(|f| f.estado == "encolado").unwrap();
    assert_eq!(nueva.pr, Some(7));
    assert_eq!(relay_gate::cola::head_de(nueva).unwrap_or_default(), c.head);
    assert!(filas.iter().all(|f| f.estado != "espera"), "{filas:?}");
    assert!(
        hechos.contains(&("G-1".to_string(), "rojo".to_string())),
        "{hechos:?}"
    );
    assert!(
        hechos.contains(&(nueva.id.clone(), "encolado".to_string())),
        "{hechos:?}"
    );
}
