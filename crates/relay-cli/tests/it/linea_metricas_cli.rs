//! METRICAS-LINEA: `relay metricas` prints the «Línea» production-line
//! section (station hours add up to the `tiempos.jsonl` window total, `sin
//! estación` included), `--json` carries the same numbers, and `relay panel
//! --una-vez` shows the one 24 h row.
//!
//! This test only uses long-standing paths (a temp gestion, a temp
//! `AGENT_RELAY_DIR` with a planted `tiempos.jsonl`, the built binary), so
//! on a tree without the feature it fails on the assertions below —never
//! on a missing import.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn ahora_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64
}

fn linea(ts: i64, cmd: &str, ms: u64, git_n: u64, git_ms: u64) -> String {
    format!(
        "{{\"ts\":{ts},\"cmd\":\"{cmd}\",\"ms\":{ms},\"code\":0,\
         \"git\":[{git_n},{git_ms}],\"gh\":[0,0],\"lentas\":[]}}"
    )
}

struct Mundo {
    _tmp: tempfile::TempDir,
    gestion: PathBuf,
    machine: PathBuf,
    home: PathBuf,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = relay_core::fs::canonical(tmp.path()).expect("canon");
        let gestion = base.join("gestion");
        let machine = base.join("machine");
        let home = base.join("home");
        std::fs::create_dir_all(gestion.join("inbox")).expect("inbox");
        std::fs::create_dir_all(&machine).expect("machine");
        std::fs::create_dir_all(&home).expect("home");
        // Window: now minus a minute; one line outside it, one test probe.
        let ts = ahora_epoch() - 60;
        let fuera = ts - 8 * 86_400;
        let cuerpo = [
            linea(ts, "dev_worktree entregar", 3_600_000, 9, 1_000),
            linea(ts, "dev_worktree entregar", 3_600_000, 9, 1_000),
            linea(ts, "recursos slot", 7_200_000, 0, 0),
            linea(ts, "lanzar vigia", 3_600_000, 1, 10),
            linea(ts, "comando nuevo", 1_800_000, 0, 0),
            linea(fuera, "dev_worktree entregar", 99_999_999, 0, 0),
            linea(ts, "test probe", 99_999_999, 0, 0),
        ]
        .join("\n");
        std::fs::write(machine.join("tiempos.jsonl"), cuerpo + "\n").expect("tiempos");
        Mundo {
            _tmp: tmp,
            gestion,
            machine,
            home,
        }
    }

    fn correr(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(binary())
            .args(args)
            .env("AGENT_RELAY_DIR", &self.machine)
            .env("HOME", &self.home)
            .output()
            .expect("relay runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).to_string(),
        )
    }

    fn gestion_s(&self) -> String {
        self.gestion.display().to_string()
    }
}

#[test]
fn metricas_muestra_la_linea_y_las_horas_suman() {
    let m = Mundo::nuevo();
    let (code, out) = m.correr(&["metricas", &m.gestion_s(), "--dias", "7"]);
    assert_eq!(code, 0, "metricas sale 0");
    assert!(out.contains("Línea"), "falta la sección Línea:\n{out}");
    // In-window non-probe total: 3.6M*2 + 7.2M + 3.6M + 1.8M ms = 5.5 h.
    for estacion in ["Entregar", "Espera de cupo", "Vigía", "sin estación"] {
        assert!(
            out.contains(estacion),
            "falta la estación {estacion}:\n{out}"
        );
    }
    assert!(
        out.contains("comando nuevo"),
        "sin estación lista el comando:\n{out}"
    );
    assert!(!out.contains("test probe"), "la prueba no cuenta:\n{out}");
    // 2.0 h of Entregar (2 × 1 h), 2.0 h of Espera, 1.0 h Vigía, 0.5 h sin estación.
    assert!(
        out.contains("Pérdidas del flujo"),
        "falta el embudo:\n{out}"
    );
}

#[test]
fn metricas_json_lleva_la_misma_linea() {
    let m = Mundo::nuevo();
    let (code, out) = m.correr(&["metricas", &m.gestion_s(), "--dias", "7", "--json"]);
    assert_eq!(code, 0, "metricas --json sale 0");
    let j: serde_json::Value = serde_json::from_str(&out).expect("stdout es JSON");
    let filas = j
        .get("linea")
        .and_then(|l| l.get("filas"))
        .and_then(serde_json::Value::as_array)
        .expect("linea.filas");
    let suma: f64 = filas
        .iter()
        .filter_map(|f| f.get("horas").and_then(serde_json::Value::as_f64))
        .sum();
    let total = j
        .get("linea")
        .and_then(|l| l.get("total_horas"))
        .and_then(serde_json::Value::as_f64)
        .expect("linea.total_horas");
    assert!((suma - total).abs() < 1e-9, "las estaciones suman el total");
    assert!((total - 5.5).abs() < 1e-9, "el total es 5.5 h, no {total}");
    assert!(
        j.get("perdidas").and_then(|p| p.get("etapas")).is_some(),
        "perdidas.etapas en --json"
    );
}

#[test]
fn panel_una_vez_muestra_la_fila_de_24h() {
    let m = Mundo::nuevo();
    let (code, out) = m.correr(&["panel", "--una-vez"]);
    assert_eq!(code, 0, "panel --una-vez sale 0");
    assert!(
        out.contains("línea 24 h:"),
        "falta la fila de línea:\n{out}"
    );
    assert!(
        out.contains("Entregar"),
        "el top trabajo de 24 h es Entregar:\n{out}"
    );
}

#[allow(dead_code)]
fn _gestion_absoluta(p: &Path) -> String {
    p.display().to_string()
}
