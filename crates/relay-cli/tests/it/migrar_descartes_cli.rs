//! `relay dev_worktree migrar-descartes`: queue-discarded requests with a
//! live receipt get their terminal receipt behind a verified backup.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

struct Mundo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        Mundo { _tmp: tmp, root }
    }

    fn en_cola_descartada(&self, id: &str, motivo: &str) {
        std::fs::write(
            self.root
                .join(".lanzar")
                .join(format!("{id}.json.discarded")),
            json!({"id": id, "status": "discarded", "motivo": motivo}).to_string(),
        )
        .unwrap();
    }

    fn recibo(&self, id: &str, status: &str, commit: &str) {
        let mut r = json!({"id": id, "ticket": "T-9", "status": status});
        if !commit.is_empty() {
            r["commit"] = json!(commit);
        }
        std::fs::write(
            self.root.join(".lanzar").join(format!("{id}.delivery")),
            r.to_string(),
        )
        .unwrap();
    }

    /// Current receipt: the `recibos` row first (FUENTE-UNICA-R4: migrated
    /// receipts project the row); the staged legacy file for skipped rows
    /// that were never projected.
    fn leer_recibo(&self, id: &str) -> Value {
        if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&self.root)) {
            if let Ok(pid) = relay_core::ids::PedidoId::nuevo(id) {
                if let Ok(Some(v)) = relay_log::mostrar_recibo(&base, &self.root, &pid) {
                    return v;
                }
            }
        }
        serde_json::from_str(
            &std::fs::read_to_string(self.root.join(".lanzar").join(format!("{id}.delivery")))
                .unwrap(),
        )
        .unwrap()
    }

    fn migrar(&self, extra: &[&str]) -> (i32, Value, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .arg("dev_worktree")
            .arg("migrar-descartes")
            .arg(&self.root)
            .args(extra)
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            serde_json::from_str(String::from_utf8_lossy(&o.stdout).trim()).unwrap_or(Value::Null),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    }

    fn respaldos(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let archivo = self.root.join(".lanzar").join("archivo");
        let mut pila = vec![archivo];
        while let Some(dir) = pila.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path();
                if p.is_dir() {
                    pila.push(p);
                } else if p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with(".delivery"))
                {
                    out.push(p);
                }
            }
        }
        out
    }
}

/// Live receipts behind a discarded queue record go terminal with the queue
/// motive, behind a verified backup; the rest is reported and skipped.
#[test]
fn queue_discarded_receipts_go_terminal_behind_a_backup() {
    let m = Mundo::nuevo();
    m.en_cola_descartada("T-9--PM-a--001", "ya no");
    m.recibo("T-9--PM-a--001", "encolado", "");
    m.en_cola_descartada("T-9--PM-a--002", "bloqueado antes");
    m.recibo("T-9--PM-a--002", "bloqueado", "");
    // Already terminal: reported, untouched.
    m.en_cola_descartada("T-9--PM-a--003", "ya no");
    m.recibo("T-9--PM-a--003", "descartado", "");
    // A delivery commit needs a human: reported, untouched.
    m.en_cola_descartada("T-9--PM-a--004", "ya no");
    m.recibo("T-9--PM-a--004", "delivered", "abc1234");
    // No receipt at all: reported, nothing invented.
    m.en_cola_descartada("T-9--PM-a--005", "ya no");

    let (code, v, err) = m.migrar(&[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["migrados"], 2, "{v}");
    assert_eq!(v["total"], 5, "{v}");

    let r1 = m.leer_recibo("T-9--PM-a--001");
    assert_eq!(r1["status"], "descartado");
    assert_eq!(r1["motivo"], "ya no");
    let r2 = m.leer_recibo("T-9--PM-a--002");
    assert_eq!(
        (r2["status"].as_str(), r2["motivo"].as_str()),
        (Some("descartado"), Some("bloqueado antes"))
    );
    // Skipped rows keep their receipts byte for byte.
    assert_eq!(m.leer_recibo("T-9--PM-a--003")["status"], "descartado");
    assert_eq!(m.leer_recibo("T-9--PM-a--004")["status"], "delivered");

    // One verified backup per migrated receipt, holding the original bytes.
    let respaldos = m.respaldos();
    assert_eq!(respaldos.len(), 2, "{respaldos:?}");
    for r in &respaldos {
        let nombre = r.file_name().unwrap().to_string_lossy().into_owned();
        let id = nombre.trim_end_matches(".delivery");
        let original_status = if id.ends_with("001") {
            "encolado"
        } else {
            "bloqueado"
        };
        let copia: Value = serde_json::from_str(&std::fs::read_to_string(r).unwrap()).unwrap();
        assert_eq!(copia["status"], original_status, "{nombre}");
    }

    // Idempotent: a second pass migrates nothing.
    let (code, v, err) = m.migrar(&[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["migrados"], 0, "{v}");
}

/// Dry run reports without touching anything.
#[test]
fn dry_run_reports_without_writing() {
    let m = Mundo::nuevo();
    m.en_cola_descartada("T-9--PM-a--001", "ya no");
    m.recibo("T-9--PM-a--001", "lanzado", "");
    let (code, v, err) = m.migrar(&["--seco"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        (v["migrados"].as_u64(), v["seco"].as_bool()),
        (Some(0), Some(true)),
        "{v}"
    );
    assert_eq!(m.leer_recibo("T-9--PM-a--001")["status"], "lanzado");
    assert!(m.respaldos().is_empty());
    let estados: Vec<&str> = v["filas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["estado"].as_str().unwrap())
        .collect();
    assert_eq!(estados, vec!["pendiente"]);
}
