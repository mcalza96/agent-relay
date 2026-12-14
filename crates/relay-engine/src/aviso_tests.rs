//! Per-test gate notices (GATE-INFORME-TESTS): tell each project's PO
//! which of its tests cost the most gate time, and which ones are flaky.
//!
//! One drain pass per gestion (`daemon::tick`, next to
//! `preview_espera::pasar`): gate rows of the last
//! [`relay_gate::informe_tests::WINDOW_DAYS`] days with JUnit data give the
//! slowest tests and the flaky ones; thresholds come from the project's
//! `[gate_tests]` table (`proyecto.toml`, defaults rule, never
//! gate-defining). Each notice is one `[encargo]` with a per-test
//! `--objeto test:<proyecto>:<id>` to the PO, ensured through the single
//! commitment point: an open commitment on that object sends nothing
//! (no repeats), and the engine closes the row when the full suite stops
//! reporting the test ([`relay_log::compromiso::movimiento`]).
//!
//! Nothing goes out without data: a project without JUnit rows in the
//! window stays silent.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::Path;

use relay_gate::informe_tests as informe;

/// One drain pass over the gate rows of `gestion`; one log line per notice
/// that went out. Notices go to the PO mailbox of the project, once per
/// test: an open `test:` commitment on it sends nothing.
pub fn pasar(
    base: &rusqlite::Connection,
    raiz: &Path,
    repo: &str,
    gestion: &str,
    ahora: f64,
    cuando: &str,
    avisos: &mut dyn crate::daemon::Avisar,
) -> Vec<String> {
    let proyecto = Path::new(repo)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("proyecto")
        .to_string();
    let thresholds = relay_config::proyecto::leer(Path::new(repo))
        .map(|cfg| informe::Thresholds::from_cfg(cfg.gate_tests.as_ref()))
        .unwrap_or_default();
    let since = informe::window_since(ahora);
    let gestion_path = Path::new(gestion);
    let rows = match relay_log::consultas::gate_rows(base) {
        Ok(rows) => rows,
        Err(_) => return Vec::new(),
    };
    let owned: Vec<serde_json::Value> = rows
        .into_iter()
        .filter(|row| row.get("proyecto").and_then(|p| p.as_str()) == Some(proyecto.as_str()))
        .filter(|row| {
            row.get("inicio")
                .and_then(|s| s.as_str())
                .and_then(relay_core::tiempo::parsear_iso)
                .is_some_and(|epoch| epoch >= since)
        })
        .collect();
    if !owned.iter().any(|row| informe::has_junit(row)) {
        return Vec::new();
    }
    let refs: Vec<&serde_json::Value> = owned.iter().collect();
    let history = informe::load_history(gestion_path, &proyecto, since);
    let split = informe::phase_split(&refs);
    let suite_mean = if split.runs > 0 {
        split.suite_s / split.runs as f64
    } else {
        0.0
    };
    let slow = informe::slowest_tests(&refs, &history, suite_mean, informe::SLOWEST_SHOWN);
    let flaky = informe::flaky_tests(&refs, &history);
    let po = relay_config::po_de_upper(repo);
    let prefijo = format!("test:{proyecto}:");
    let open: BTreeSet<String> =
        relay_log::compromiso::objetos_abiertos_para(base, &po, &prefijo).unwrap_or_default();
    let notices = informe::decide(&proyecto, &slow, &flaky, &thresholds, &open);
    let mut lineas = Vec::new();
    for notice in notices {
        let objeto = informe::test_object(&proyecto, &notice.test);
        let texto = informe::notice_text(&proyecto, &notice);
        let id = format!("motor-tests:{objeto}");
        avisos.avisar(raiz, &po, &id, Some("tests-informe"), &texto, cuando);
        let facts = relay_avisos::siguiente::Hechos::default();
        let asegurado = relay_avisos::compromiso::asegurar_compromiso(
            base,
            &relay_avisos::compromiso::EnsureRequest {
                holder: &po,
                message_id: &id,
                sender: "motor",
                when: cuando,
                object: &objeto,
                origin: "tests-informe",
                facts: &facts,
            },
        );
        match asegurado {
            Ok(a) if a.is_new => {
                lineas.push(format!("tests {proyecto}: aviso {} al PO", notice.test));
            }
            Ok(_) => {}
            Err(e) => {
                lineas.push(format!(
                    "tests {proyecto}: no se aseguró {}: {e}",
                    notice.test
                ));
            }
        }
    }
    lineas
}
