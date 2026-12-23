//! PROMPT-ENTREGAR-EXACTO: el prompt auto trae el `entregar` exacto.
//!
//! El dev de un lanzamiento automático solo recibía
//! `` `<relay> dev_worktree entregar` `` pelado (sin inbox, sin `--pedido`,
//! sin `--commit`) y entregaba con el id del ticket, que `entregar` rechaza
//! con `[regla:pedido-vivo]`. El prompt generado por `lanzar_auto` debe
//! traer la línea exacta del constructor compartido con `prompt::armar`:
//! inbox, `--pedido <id del pedido lanzado>` y el SHA de su worktree.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::lanzador::encolar::{abierto_sin, encolar, estado_de, Fuentes, Pedido, Puerto};
use relay_engine_entrega::lanzador::auto::lanzar_auto;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::process::Command;

/// Every session is dead for `encolar`. The machine quota does not ask
/// this port: it reads the installed harness, see [`cupo_amplio`].
struct Muerto;
impl Puerto for Muerto {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        Some(false)
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        Some("muerta")
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

struct Falso;
impl Puerto for Falso {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        None
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        None
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

/// Mundo mínimo: una gestión con un ticket `pending` lanzable sin prompt
/// propio (sin `prompts/<T>-dev.md` ni `## Prompt dev`) y un proyecto cuyo
/// `local.toml` apunta a su inbox. Devuelve (dir temporal, proyecto, inbox).
fn mundo() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
    let gestion = base.join("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::write(epic.join("tickets/T-1.md"), "# T-1\n\n## Qué\nHaz T-1.\n").unwrap();
    std::fs::write(
        epic.join("STATUS.md"),
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | T-1 | pm/x |  | pending |  |  |  |\n",
    )
    .unwrap();
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(root.join("PM-x.md"), "").unwrap();
    let project = base.join("app");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&project)
        .status()
        .unwrap();
    std::fs::write(
        project.join(".agent-relay/local.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    // Casa vacía: la proyección no lee el registro real de proyectos.
    let casa = base.join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    (tmp, project, root)
}

/// El prompt auto generado por `lanzar_auto` contiene `--pedido <id>` con
/// el id del pedido lanzado, la ruta del inbox y el `git -C` de su worktree
/// (la misma línea exacta que `prompt::armar` agrega al lanzar).
#[test]
fn el_prompt_auto_trae_el_entregar_exacto_del_pedido_lanzado() {
    let (_tmp, project, root) = mundo();
    let ids = lanzar_auto(&root, Some(&project), None, &Falso);
    assert_eq!(
        ids.len(),
        1,
        "lanzar_auto encola el ticket lanzable: {ids:?}"
    );
    let id = &ids[0];
    let texto = std::fs::read_to_string(root.join(".lanzar/prompts-auto/T-1-auto.md")).unwrap();
    assert!(
        texto.contains(&format!("--pedido {id}")),
        "falta --pedido {id} en el prompt auto:\n{texto}"
    );
    assert!(
        texto.contains(&*root.to_string_lossy()),
        "falta la ruta del inbox {} en el prompt auto:\n{texto}",
        root.display()
    );
    let dir = relay_engine_base::lanzamiento::ubicacion(&project, id).0;
    let exacta = format!(
        "dev_worktree entregar {} --pedido {id} --commit $(git -C {} rev-parse HEAD)",
        root.display(),
        dir.display()
    );
    assert!(
        texto.contains(&exacta),
        "falta la línea exacta {exacta:?} en el prompt auto:\n{texto}"
    );
}

/// LANZAR-SIN-PM: a lane with no `PM-*` mailbox still launches, and the
/// canonical dev prompt names no PM and ends in «Entrega y termina».
#[test]
fn a_lane_without_pm_launches_and_the_canonical_prompt_names_no_pm() {
    let (_tmp, project, root) = mundo();
    let gestion = root.parent().unwrap();
    std::fs::remove_file(root.join("PM-x.md")).unwrap();
    std::fs::write(
        gestion.join("epic-x/STATUS.md"),
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | T-1 | sin-pm |  | pending |  |  |  |\n",
    )
    .unwrap();
    let ids = lanzar_auto(&root, Some(&project), None, &Falso);
    assert_eq!(ids.len(), 1, "no PM owner is no block: {ids:?}");
    let texto = std::fs::read_to_string(root.join(".lanzar/prompts-auto/T-1-auto.md")).unwrap();
    // The worktree path may spell PM (the ticket id); the prompt itself
    // must not.
    let base = root.parent().unwrap().parent().unwrap();
    let sin_rutas = texto.replace(&base.to_string_lossy().into_owned(), "<base>");
    assert!(
        !sin_rutas.contains("PM"),
        "the prompt names no PM:\n{texto}"
    );
    assert!(
        texto.trim_end().ends_with("Entrega y termina."),
        "the prompt ends in the delivery:\n{texto}"
    );
}

/// AUTO-DEV-HARNESS: a PM registered on another harness never decides the
/// dev's harness. The automatic launch leaves it to the project's
/// `[roles.dev].harness` (2026-12-16: PM-ejecutable on opencode sent two
/// auto launches to opencode while the project ran devs on claude).
#[test]
fn el_lanzamiento_auto_no_hereda_el_harness_del_pm() {
    let (_tmp, project, root) = mundo();
    std::fs::write(
        root.join(".pm-sessions.json"),
        r#"{"PM-x": {"id": "ses-pm", "harness": "opencode"}}"#,
    )
    .unwrap();
    let ids = lanzar_auto(&root, Some(&project), None, &Falso);
    assert_eq!(
        ids.len(),
        1,
        "lanzar_auto encola el ticket lanzable: {ids:?}"
    );
    let v = relay_log::receipt_at(&root, &ids[0]).expect("pedido encolado");
    assert_eq!(
        v.get("harness"),
        Some(&Value::Null),
        "el pedido auto tomó el harness del PM: {v}"
    );
}

/// Raises the machine quota of the test's own `AGENT_RELAY_DIR` above the
/// seeded log entries. The quota asks the installed harness for each
/// session: without one (a clean machine) nobody can tell, so every entry
/// holds a slot and the ticket would wait for quota.
fn cupo_amplio() {
    let casa = std::path::PathBuf::from(std::env::var_os("AGENT_RELAY_DIR").unwrap());
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(casa.join("config.toml"), "[topes]\ndevs_maquina = 100\n").unwrap();
}

/// LANZAR-SIN-RECORRER-TODO: `lanzar_auto` reads the queue, the gate
/// queue, the signatures and the processed sessions a number of times
/// that does not grow with the launch log (3 vs 30 receipt-less
/// entries). The counters sit at the real readings
/// (`vida_lecturas::{cola_leida, Lecturas::leer, firmas, procesados,
/// en_gate}`); the quota and `encolar` read apart, so no count is
/// pinned to one.
#[test]
fn lanzar_auto_lee_las_fuentes_lo_mismo_con_3_y_con_30_entradas_sin_recibo() {
    use relay_engine_base::proyeccion::conteo;
    let mut corridas: Vec<[usize; 4]> = Vec::new();
    for n in [3_usize, 30] {
        let (_tmp, project, root) = mundo();
        cupo_amplio();
        let mut log = String::new();
        for i in 0..n {
            log.push_str(
                &json!({
                    "id": format!("TX-{i}--PM-x--20261201000000-{i}"),
                    "ticket": format!("TX-{i}"),
                    "session": format!("ses_tx{i}"),
                    "status": "launched",
                })
                .to_string(),
            );
            log.push('\n');
        }
        std::fs::write(root.join(".lanzar/log"), log).unwrap();
        let gestion = root.parent().unwrap();
        conteo::reiniciar();
        let ids = lanzar_auto(&root, Some(&project), None, &Muerto);
        assert_eq!(ids.len(), 1, "T-1 lanza con {n} entradas: {ids:?}");
        corridas.push([
            conteo::cuantas("cola", gestion),
            conteo::cuantas("gate", gestion),
            conteo::cuantas("firmas", gestion),
            conteo::cuantas("procesados", gestion),
        ]);
    }
    let (tres, treinta) = (corridas[0], corridas[1]);
    assert!(
        tres.iter().all(|c| *c > 0),
        "las fuentes se leyeron de verdad: {tres:?}"
    );
    assert_eq!(
        tres, treinta,
        "mismo número de lecturas con 3 y con 30 entradas sin recibo"
    );
}

/// A port that only sees `ses_viva` alive.
struct PorSesion;
impl Puerto for PorSesion {
    fn corriendo(&self, e: &Value) -> Option<bool> {
        Some(e.get("session").and_then(Value::as_str) == Some("ses_viva"))
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        Some("ocupada")
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

/// LANZAR-SIN-RECORRER-TODO 1: one [`Fuentes`] read answers the same
/// state table as the per-entry readings did — with receipt, queued,
/// blocked, live gate, signed, processed, dev alive, dev dead.
#[test]
fn la_decision_sobre_fuentes_leidas_resuelve_la_tabla_de_estados() {
    let tmp = tempfile::tempdir().unwrap();
    let gestion = relay_core::fs::canonical(tmp.path()).unwrap();
    let root = gestion.join("inbox");
    let cola = root.join(".lanzar");
    std::fs::create_dir_all(&cola).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    let id = |caso: &str| format!("{caso}--PM-x--20261201000000-1");
    let (recibo, encolado, bloqueado, gate, firmado, procesado, vivo, muerto) = (
        id("TREC"),
        id("TCOLA"),
        id("TBLOQ"),
        id("TGATE"),
        id("TFIRM"),
        id("TPROC"),
        id("TVIVO"),
        id("TMUER"),
    );
    std::fs::write(
        cola.join(format!("{encolado}.json")),
        json!({"id": encolado, "ticket": "T-70"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        cola.join(format!("{bloqueado}.json.blocked")),
        json!({"id": bloqueado, "ticket": "T-71"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        cola.join(format!("{recibo}.delivery")),
        json!({"id": &recibo, "status": "delivered"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        cola.join(format!("{firmado}.delivery")),
        json!({"id": &firmado, "status": "delivered", "pr": 77}).to_string(),
    )
    .unwrap();
    std::fs::write(
        gestion.join(".sesiones/aprobaciones.jsonl"),
        "{\"pr\":77,\"por\":\"po\"}\n",
    )
    .unwrap();
    std::fs::write(
        gestion.join(".sesiones/gate-cola.jsonl"),
        format!(
            "{}\n",
            json!({"id": "G-1", "seq": 1, "tipo": "entrega", "estado": "corriendo", "ticket": "T-73", "request_id": &gate})
        ),
    )
    .unwrap();
    std::fs::write(cola.join(".aviso-dev"), "ses_proc\n").unwrap();

    // The launch-log ids: everything but the merely queued one, which
    // was never launched.
    let ids: BTreeSet<String> = [
        &recibo, &bloqueado, &gate, &firmado, &procesado, &vivo, &muerto,
    ]
    .into_iter()
    .cloned()
    .collect();
    let fuentes = Fuentes::leer(&root, ids);
    assert_eq!(fuentes.error_base(), None, "sin base no hay base rota");
    let casos: Vec<(Value, &str)> = vec![
        (json!({"id": &recibo}), "entregado"),
        (json!({"id": &encolado}), "encolado"),
        (json!({"id": &bloqueado}), "bloqueado"),
        (json!({"id": &gate, "session": "ses_gate"}), "en_gate"),
        (json!({"id": &firmado}), "firmado"),
        (
            json!({"id": &procesado, "session": "ses_proc"}),
            "sin_entrega",
        ),
        (json!({"id": &vivo, "session": "ses_viva"}), "lanzado"),
        (
            json!({"id": &muerto, "session": "ses_muerta"}),
            "sin_entrega",
        ),
    ];
    for (entrada, esperado) in casos {
        assert_eq!(
            estado_de(&entrada, &fuentes, &PorSesion),
            esperado,
            "{entrada}"
        );
    }
}

/// LANZAR-SIN-RECORRER-TODO 3 (fresh reading): a request that lands in
/// the queue after a first `abierto_sin` snapshot is seen by `encolar`,
/// which re-reads under the launch lock — never from the earlier pass.
#[test]
fn encolar_relee_la_cola_y_no_lanza_dos_veces_lo_ya_encolado() {
    let (_tmp, project, root) = mundo();
    let gestion = root.parent().unwrap().to_path_buf();
    let prompt = gestion.join("T-1.md");
    std::fs::write(&prompt, "TO: dev T-1\n").unwrap();
    assert_eq!(abierto_sin(&root, "T-1", false, &Muerto, None), None);
    let id = "T-1--PM-x--20261201000000-99";
    std::fs::write(
        root.join(format!(".lanzar/{id}.json")),
        json!({"id": id, "ticket": "T-1", "status": "pending"}).to_string(),
    )
    .unwrap();
    let (prompt_s, project_s) = (prompt.to_string_lossy(), project.to_string_lossy());
    let q = Pedido {
        root: &root,
        ticket: "T-1",
        prompt: &prompt_s,
        sender: None,
        retry: false,
        cause: None,
        retry_sha: None,
        project: Some(&project_s),
        harness: None,
        modelo: None,
        rework: None,
    };
    let err = encolar(&q, &Muerto).unwrap_err();
    assert!(
        err.contains("en cola, no reintentes") && err.contains(id),
        "{err}"
    );
    let en_cola: Vec<_> = std::fs::read_dir(root.join(".lanzar"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
        .collect();
    assert_eq!(en_cola.len(), 1, "nada nuevo se encoló");
}

/// LANZAR-SIN-RECORRER-TODO 4: an event base that exists but does not
/// open refuses the whole `lanzar_auto` pass — nothing enqueued, and
/// the reason in the launcher registry (`tick.log`).
#[test]
fn lanzar_auto_no_encola_nada_si_la_base_de_eventos_no_abre() {
    let (_tmp, project, root) = mundo();
    let ruta_db = relay_log::ruta_db(&root);
    std::fs::create_dir_all(ruta_db.parent().unwrap()).unwrap();
    std::fs::write(&ruta_db, "esto no es una base sqlite\n".repeat(64)).unwrap();
    let ids = lanzar_auto(&root, Some(&project), None, &Falso);
    assert!(ids.is_empty(), "nada se encola en esa pasada: {ids:?}");
    let en_cola: Vec<_> = std::fs::read_dir(root.join(".lanzar"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
        .collect();
    assert!(en_cola.is_empty(), "sin filas nuevas en la cola");
    let tick = std::fs::read_to_string(root.join(".lanzar/tick.log")).unwrap();
    assert!(
        tick.contains("base de eventos") && tick.contains("no abre"),
        "el motivo quedó en el registro del lanzador:\n{tick}"
    );
}
