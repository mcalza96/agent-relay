//! REQUEST-STATES-CLEAN R2: one test per criterion over the touched paths.
//!
//! C1 enqueue supersede + keep-notice, C3 launching deadline, C4 old names
//! read as new (plus the no-twins lock), C5 orphan supersede. C6 and C7 are
//! covered in `relay-cli` (`descartar_cli`, `request_reconcile_cli`).
//! Additive only: no existing assertion is modified.

#![allow(clippy::unwrap_used)]

use relay_engine::avanzar::vencer_lanzamientos;
use relay_engine::lanzador::encolar::{abierto, encolar, trabajo_por_rescatar, Pedido, Puerto};
use relay_engine::reacciones::{lanzamiento_vencido, Lanzamiento};
use relay_engine::reconciliar::{decidir_huerfanos, Efecto, Vista};
use relay_engine::vida::{estado, Estado, Observado};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Muerta;
impl Puerto for Muerta {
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

struct Mundo {
    _d: tempfile::TempDir,
    project: PathBuf,
    root: PathBuf,
    prompt: PathBuf,
}

fn mundo() -> Mundo {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let (project, gestion) = (base.join("app"), base.join("gestion"));
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&project)
        .status()
        .unwrap();
    Command::new("git")
        .args(["config", "user.email", "t@t.t"])
        .current_dir(&project)
        .status()
        .unwrap();
    Command::new("git")
        .args(["config", "user.name", "t"])
        .current_dir(&project)
        .status()
        .unwrap();
    std::fs::write(project.join("f.txt"), "hola\n").unwrap();
    Command::new("git")
        .args(["add", "."])
        .current_dir(&project)
        .status()
        .unwrap();
    Command::new("git")
        .args(["commit", "-qm", "base"])
        .current_dir(&project)
        .status()
        .unwrap();
    std::fs::write(
        project.join(".agent-relay/local.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(
        root.join(".pm-sessions.json"),
        json!({"PM-x": {"session": "ses_pm"}}).to_string(),
    )
    .unwrap();
    let prompt = gestion.join("T-1.md");
    std::fs::write(&prompt, "TO: dev T-1\n").unwrap();
    Mundo {
        _d: d,
        project,
        root,
        prompt,
    }
}

fn pedido<'a>(m: &'a Mundo, prompt: &'a str, retry: bool, cause: Option<&'a str>) -> Pedido<'a> {
    Pedido {
        root: &m.root,
        pm: "PM-x",
        ticket: "T-1",
        prompt,
        sender: None,
        retry,
        cause,
        retry_sha: None,
        project: m.project.to_str(),
        linea: None,
        harness: None,
    }
}

fn cabeza(project: &Path) -> String {
    let o = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(project)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// C1: a relaunch supersedes the clean, commit-less earlier request at
/// enqueue time, without `--retry`.
#[test]
fn relanzar_supersede_al_anterior_limpio_sin_commit() {
    let m = mundo();
    let viejo = "T-1--PM-x--20261201000000-1";
    std::fs::write(
        m.root.join(".lanzar/log"),
        format!("{{\"id\":\"{viejo}\",\"ticket\":\"T-1\",\"session\":\"ses_muerta\",\"status\":\"launched\"}}\n"),
    )
    .unwrap();
    std::fs::write(
        m.root.join(format!(".lanzar/{viejo}.delivery")),
        json!({"id": viejo, "status": "lanzado"}).to_string(),
    )
    .unwrap();
    assert_eq!(abierto(&m.root, "T-1", false, &Muerta), None);
    let nuevo = encolar(
        &pedido(&m, m.prompt.to_str().unwrap(), false, None),
        &Muerta,
    )
    .unwrap();
    assert_ne!(nuevo, viejo);
    // FUENTE-UNICA-R4: row first (batch gap-fill), staged file only when
    // nothing was projected (kept-with-work case).
    let recibo: Value = {
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&m.root));
        let pid = relay_core::ids::PedidoId::nuevo(viejo).unwrap();
        let docs = relay_log::mostrar_recibos(base.as_ref(), &m.root, &[pid]).unwrap();
        docs.get(viejo).cloned().flatten().unwrap()
    };
    // RETRY-DESDE-TRABAJANDO: the predecessor was only `lanzado` (never
    // delivered), so it lands `Descartado`, still pointing at its replacement.
    assert_eq!(recibo["status"], "descartado");
    assert_eq!(recibo["superseded_by"], nuevo);
}

/// C1: the earlier request with work to rescue stays, and the enqueue still
/// goes through (the single keep-notice names it).
#[test]
fn relanzar_conserva_al_anterior_con_trabajo() {
    let m = mundo();
    let viejo = "T-1--PM-x--20261201000000-1";
    std::fs::write(m.project.join("sucio.txt"), "sin commit\n").unwrap();
    std::fs::write(
        m.root.join(".lanzar/log"),
        json!({
            "id": viejo, "ticket": "T-1", "session": "ses_muerta",
            "status": "launched", "directory": m.project.to_str().unwrap(),
            "base": cabeza(&m.project),
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        m.root.join(format!(".lanzar/{viejo}.delivery")),
        json!({"id": viejo, "status": "lanzado"}).to_string(),
    )
    .unwrap();
    let nuevo = encolar(
        &pedido(&m, m.prompt.to_str().unwrap(), false, None),
        &Muerta,
    )
    .unwrap();
    assert_ne!(nuevo, viejo);
    // FUENTE-UNICA-S2 item 4b: the strict batch reads the table only;
    // the kept-with-work receipt was never projected, so this read goes
    // through the root reader (row first, staged file for the gap).
    let recibo: Value = relay_log::receipt_at(&m.root, viejo).unwrap();
    assert_eq!(recibo["status"], "lanzado");
}

/// C1: `trabajo_por_rescatar` over worktree evidence only.
#[test]
fn trabajo_por_rescatar_mira_suciedad_y_commits() {
    let m = mundo();
    Command::new("git")
        .args(["add", "-A"])
        .current_dir(&m.project)
        .status()
        .unwrap();
    Command::new("git")
        .args(["commit", "-qm", "config"])
        .current_dir(&m.project)
        .status()
        .unwrap();
    let limpia =
        json!({"id": "x", "directory": m.project.to_str().unwrap(), "base": cabeza(&m.project)});
    assert!(!trabajo_por_rescatar(&m.root, &limpia));
    std::fs::write(m.project.join("otra.txt"), "nueva\n").unwrap();
    assert!(trabajo_por_rescatar(&m.root, &limpia));
    std::fs::remove_file(m.project.join("otra.txt")).unwrap();
    std::fs::write(m.project.join("f.txt"), "cambio\n").unwrap();
    Command::new("git")
        .args(["commit", "-qam", "avance"])
        .current_dir(&m.project)
        .status()
        .unwrap();
    assert!(trabajo_por_rescatar(&m.root, &limpia));
    assert!(!trabajo_por_rescatar(&m.root, &json!({"id": "x"})));
}

/// C3: 14 min stays, 15 min without a session discards.
#[test]
fn lanzamiento_vence_solo_sin_sesion_y_pasado_el_tope() {
    let base = Lanzamiento {
        estado: "launching",
        sesion: None,
        inicio: Some(0.0),
        ahora: 840.0,
        tope_s: 900.0,
    };
    assert!(!lanzamiento_vencido(&base));
    let tarde = Lanzamiento {
        ahora: 960.0,
        ..base
    };
    assert!(lanzamiento_vencido(&tarde));
    assert!(!lanzamiento_vencido(&Lanzamiento {
        sesion: Some("ses_1"),
        ..tarde
    }));
    assert!(!lanzamiento_vencido(&Lanzamiento {
        estado: "pending",
        ..tarde
    }));
    assert!(!lanzamiento_vencido(&Lanzamiento {
        inicio: None,
        ..tarde
    }));
}

/// C3: the motor pass discards the expired claim and keeps the rest.
#[test]
fn vencer_lanzamientos_descarta_solo_el_vencido() {
    let m = mundo();
    let dir = m.root.join(".lanzar");
    let vieja = "T-1--PM-x--1";
    std::fs::write(
        dir.join(format!("{vieja}.json.claim")),
        json!({"id": vieja, "ticket": "T-1", "pm": "PM-x", "status": "launching"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("T-1--PM-x--2.json.claim"),
        json!({"id": "T-1--PM-x--2", "ticket": "T-1", "status": "launching", "session": "ses_1"})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("T-1--PM-x--3.json.claim"),
        json!({"id": "T-1--PM-x--3", "status": "pending"}).to_string(),
    )
    .unwrap();
    let ahora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        + 3600.0;
    assert_eq!(
        vencer_lanzamientos(&m.root, ahora, 900.0),
        vec![vieja.to_string()]
    );
    assert!(!dir.join(format!("{vieja}.json.claim")).exists());
    // FUENTE-UNICA-R4: the discard lands in the row only.
    let descartado: Value = {
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&m.root)).unwrap();
        let pid = relay_core::ids::PedidoId::nuevo(vieja).unwrap();
        let docs = relay_log::mostrar_recibos(Some(&base), &dir, &[pid]).unwrap();
        docs.get(vieja).cloned().flatten().unwrap()
    };
    assert_eq!(descartado["status"], "discarded");
    assert_eq!(descartado["motivo"], "launch failed");
    assert!(dir.join("T-1--PM-x--2.json.claim").is_file());
    assert!(dir.join("T-1--PM-x--3.json.claim").is_file());
}

fn observado<'a>(recibo: &'a Value) -> Observado<'a> {
    Observado {
        recibo: Some(recibo),
        en_cola: &|| Option::<relay_engine::vida::Estado>::None,
        lanzado: &|| false,
        en_gate: &|| false,
        procesado: &|_| false,
        firmado: &|_| false,
        corriendo: &|| None,
        nacio_muerta: &|| false,
    }
}

/// C4: every old spelling reads as its canonical state.
#[test]
fn los_nombres_viejos_se_leen_como_los_nuevos() {
    for (viejo, nuevo, esperado) in [
        ("descartado", "discarded", Estado::Descartado),
        ("discarded", "discarded", Estado::Descartado),
        ("dropped", "discarded", Estado::Descartado),
        ("bloqueado", "blocked", Estado::Bloqueado),
        ("blocked", "blocked", Estado::Bloqueado),
        ("cerrado", "closed", Estado::Cerrado),
        ("closed", "closed", Estado::Cerrado),
    ] {
        let recibo = json!({"status": viejo});
        let entrada = json!({"id": "x"});
        let (estado, _) = estado(&entrada, &observado(&recibo));
        assert_eq!(estado, esperado, "{viejo} != {nuevo}");
    }
}

/// C4 lock (M-93012): no twins. Every reader with a state list normalizes
/// against the single vocabulary instead of growing its own list.
#[test]
fn cada_lector_con_lista_normaliza_contra_el_vocabulario_unico() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR"));
    let archivos = [
        "src/vida.rs",
        "src/cola_lanzar.rs",
        "src/avanzar.rs",
        "src/reglas/mod.rs",
        "src/reglas/integrar.rs",
        "src/reglas/reanudar.rs",
        "src/reglas/stuck.rs",
        "src/reglas/pr_quieta.rs",
        "src/reglas/registrar.rs",
        "src/reglas/reglas.rs",
        "src/reglas/entrega_autorizada.rs",
        "src/aviso_pr.rs",
        "src/motor_real.rs",
        "src/reconciliar.rs",
        "src/delivery.rs",
        "src/proyeccion/recibos.rs",
        "src/lanzador/encolar.rs",
        "src/lanzador/registrar.rs",
        "../relay-request/src/register_pr.rs",
        "../relay-request/src/recibo_escritor.rs",
        "../relay-request/src/lineas.rs",
        "../relay-request/src/lineas_descarte.rs",
        "../relay-request/src/lineas_cierre.rs",
        "../relay-log/src/consultas.rs",
        "../relay-log/src/compromiso.rs",
        "../relay-cli/src/cmd/dev_worktree_registrar.rs",
        "../relay-cli/src/cmd/archivar_cola.rs",
        "../relay-cli/src/cmd/dev_worktree_descartar_linea.rs",
        "../relay-cli/src/cmd/dev_worktree_descartar.rs",
        "../relay-cli/src/cmd/dev_worktree_retirar_ticket.rs",
        "../relay-cli/src/cmd/dev_worktree_preview.rs",
        "../relay-cli/src/cmd/request.rs",
    ];
    for relativo in archivos {
        let texto = std::fs::read_to_string(raiz.join(relativo)).unwrap();
        let con_lista = texto.contains("FINAL") || texto.contains("TERMINAL");
        assert!(
            !con_lista || texto.contains("normalizar"),
            "{relativo} compara estados sin normalizar"
        );
    }
}

struct VistaFija {
    cerrado: bool,
    trabajo: bool,
}

impl Vista for VistaFija {
    fn sha_on_main(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn pr_cerrada(&self, _: &Value) -> Option<(u64, String)> {
        None
    }
    fn relevo(&self, _: &Value, _: u64, _: &str) -> Option<u64> {
        None
    }
    fn ticket_cerrado(&self, _: &Value, _: &Path) -> bool {
        self.cerrado
    }
    fn sin_trabajo(&self, _: &Value) -> bool {
        !self.trabajo
    }
}

fn recibos(casos: &[(&str, &str)]) -> Vec<(String, Value)> {
    casos
        .iter()
        .map(|(id, status)| (id.to_string(), json!({"id": id, "status": status})))
        .collect()
}

/// C5: closed ticket + commit-less request → superseded; nothing else moves.
#[test]
fn huerfanos_solo_supersede_al_sin_trabajo_del_ticket_cerrado() {
    let gestion = Path::new("/tmp/gestion-test");
    let vista = VistaFija {
        cerrado: true,
        trabajo: false,
    };
    let efectos = decidir_huerfanos(
        &recibos(&[("a", "encolado"), ("b", "lanzado")]),
        &vista,
        gestion,
    );
    assert_eq!(
        efectos,
        vec![
            Efecto::Superseder {
                id: "a".to_string(),
                motivo: "ticket cerrado sin commits".to_string()
            },
            Efecto::Superseder {
                id: "b".to_string(),
                motivo: "ticket cerrado sin commits".to_string()
            },
        ]
    );
    assert!(decidir_huerfanos(
        &recibos(&[("a", "encolado")]),
        &VistaFija {
            cerrado: false,
            trabajo: false
        },
        gestion
    )
    .is_empty());
    assert!(decidir_huerfanos(
        &recibos(&[("a", "encolado")]),
        &VistaFija {
            cerrado: true,
            trabajo: true
        },
        gestion
    )
    .is_empty());
    for protegido in [
        "delivered",
        "verified",
        "en_gate",
        "discarded",
        "descartado",
        "closed",
        "superseded",
    ] {
        assert!(
            decidir_huerfanos(&recibos(&[("a", protegido)]), &vista, gestion).is_empty(),
            "{protegido}"
        );
    }
}
