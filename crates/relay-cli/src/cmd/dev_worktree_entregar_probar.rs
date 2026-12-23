//! `entregar --probar`: the dev runs the delivery selection once, in its own
//! worktree and with the same `gate_entrega` expansion the gate uses, and its
//! row lands in the gate book; the next `entregar` reuses it instead of
//! queueing the gate (ENTREGA-SIN-REPETIR-SUITE).
//!
//! One source: the row is written through `relay_log::gate::record_at`, the
//! same door the gate writes, and the selection command comes from
//! `proyecto.toml` (`[seleccion]`), never from a language.

#![forbid(unsafe_code)]

use relay_core::json::texto;
use relay_gate::delivery::{self, run_phases, BOOK_WARNINGS};
use relay_gate::junit::{Summary, TestDetail};
use relay_gate::seleccion::MARCA;
use relay_gate::tree::{entorno_de_fases, DevRunTmp};
use relay_git::arbol::GitCli;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::dev_worktree_entregar_pasos::filas_verdes;

/// The delivery selection of `sha` over `tree`: reuses a green row of the
/// same tree, else runs the selection phases and records its row.
pub(crate) fn probar(id: &str, entry: &Value, sha: &str, tree: &str) -> Result<Value, String> {
    let project = PathBuf::from(texto(entry, "project"));
    let dir_texto = texto(entry, "directory");
    let dir = if dir_texto.is_empty() {
        project.clone()
    } else {
        PathBuf::from(dir_texto)
    };
    let gestion = relay_config::gestion_declarada(&project);
    let nombre = project
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let git = GitCli;
    // A tree the gate already passed needs no selection: the gate's verdict
    // is the stronger one and the selection would only repeat it.
    if delivery::already_green(&git, &project, &gestion, tree) {
        return Ok(json!({
            "id": id, "sha": sha, "status": "seleccion-reusada",
            "motivo": "el gate ya dio el árbol por verde: no se corre la selección",
        }));
    }
    // Same selection over the same tree fingerprint: a recorded green is
    // not run again.
    let filas = filas_verdes(&gestion, &nombre, tree);
    if let Some(fila) = relay_gate::evidencia::verde_vigente(&filas, tree) {
        return Ok(json!({
            "id": id, "sha": sha, "status": "seleccion-reusada",
            "motivo": format!(
                "verde vigente de la selección sobre el árbol (modo {}, commit {})",
                fila.modo, fila.sha
            ),
        }));
    }
    let (config, _origen) =
        delivery::config_del_arbol(&git, &project, sha).map_err(|e| e.to_string())?;
    let base = texto(entry, "base");
    let mut extra = delivery::gate_env(&git, &project, sha, Some(base).filter(|b| !b.is_empty()));
    extra.extend(
        delivery::maquina(&project, &config)
            .map_err(|e| e.to_string())?
            .env,
    );
    let (pasos, amplia) = relay_gate::seleccion::expandir_entrega(
        pasos_de_seleccion(&config),
        &config,
        &git,
        &project,
        &extra,
    )
    .map_err(|e| e.to_string())?;
    if pasos.is_empty() {
        return Ok(json!({
            "id": id, "sha": sha, "status": "seleccion-sin-fases",
            "motivo": amplia.unwrap_or_else(|| {
                "sin fases de selección: la completa decide al mergear".to_string()
            }),
        }));
    }
    let (env, extra) = entorno_de_fases(&project, &extra, &dir);
    let tmp = DevRunTmp::new().map_err(|e| e.to_string())?;
    let inicio = std::time::Instant::now();
    // The selection is the gate's own phase set over the same tree: it runs
    // as the gate does, with its slot and its markers, never as an ad-hoc
    // dev run.
    let corrida = run_phases(
        &pasos,
        &dir,
        &env,
        &extra,
        tmp.dir(),
        config.topes.gate_tope_s,
        true,
    );
    let corrida = corrida.map_err(|e| e.to_string())?;
    let duracion = inicio.elapsed().as_secs().max(1);
    let (summary, detail, sin_dato) = leer_junit(&dir, &config);
    let conteo = relay_gate::resumen::count(summary.as_ref());
    let fallidos = conteo.as_ref().map_or(0, |c| c.fallidos + c.errores);
    let nombres = relay_gate::resumen::failure_names(summary.as_ref());
    let verde = !corrida.timed_out && corrida.code == 0 && fallidos == 0 && summary.is_some();
    let fase = relay_gate::verdict::fase_roja(&corrida.output);
    let motivo = if verde {
        amplia.clone()
    } else if corrida.timed_out {
        Some("tope: la selección excedió el tope del gate".to_string())
    } else if summary.is_none() {
        Some(format!(
            "sin-resultados: {}",
            sin_dato.unwrap_or_else(|| "la selección no dejó JUnit".to_string())
        ))
    } else if let Some(nombres) = nombres.as_ref().filter(|n| !n.is_empty()) {
        Some(format!("tests fallidos: {}", nombres.join(", ")))
    } else {
        Some(match fase {
            Some(f) => format!("fase roja: {f}"),
            None => format!("la selección salió {}", corrida.code),
        })
    };
    let mut fila = Map::new();
    fila.insert(
        "inicio".into(),
        json!(relay_core::fmt_cuando(
            relay_core::entorno::epoch_now() as i64
        )),
    );
    fila.insert("proyecto".into(), json!(nombre));
    let ticket = texto(entry, "ticket");
    fila.insert(
        "ticket".into(),
        json!((!ticket.is_empty()).then(|| ticket.to_string())),
    );
    fila.insert("sha".into(), json!(sha));
    fila.insert("tree".into(), json!(tree));
    fila.insert("etapa".into(), json!("entrega"));
    if let Some(base) = extra.get("GATE_BASE") {
        fila.insert("gate_base".into(), json!(base));
    }
    fila.insert("comando".into(), json!(pasos));
    fila.insert("modo".into(), json!("seleccion"));
    fila.insert(
        "resultado".into(),
        json!(if verde { "ok-incremental" } else { "rojo" }),
    );
    fila.insert(
        "tests".into(),
        serde_json::to_value(&conteo).unwrap_or(Value::Null),
    );
    fila.insert("fallos".into(), json!(nombres.clone().unwrap_or_default()));
    fila.insert("salida_por_hilo".into(), json!(true));
    fila.insert("duracion_s".into(), json!(duracion));
    if let Some(summary) = &summary {
        fila.insert(
            "junit".into(),
            serde_json::to_value(summary).unwrap_or(Value::Null),
        );
    }
    if !detail.is_empty() {
        fila.insert(
            "pruebas".into(),
            serde_json::to_value(&detail).unwrap_or(Value::Null),
        );
    }
    if let Some(motivo) = &motivo {
        fila.insert("motivo".into(), json!(motivo));
    }
    let fila = relay_gate::evidencia::fila_para_libro(&Value::Object(fila), BOOK_WARNINGS);
    relay_log::gate::record_at(&gestion, &fila).map_err(|e| e.to_string())?;
    if !verde {
        let ticket = texto(entry, "ticket");
        let filas = relay_log::gate::rows_resumen_for(&gestion);
        let propios = nombres.clone().unwrap_or_default();
        if let Some(flujo) = relay_gate::evidencia::rojo_del_flujo(&filas, ticket, &propios) {
            // ROJO-DEL-FLUJO: not the dev's red; it delivers and the merge
            // gate judges, instead of a rework on code that is not broken.
            return Ok(json!({
                "id": id, "sha": sha, "status": "seleccion-rojo-del-flujo",
                "motivo": format!(
                    "rojo del flujo: otros tickets fallan igual con main verde ({}); \
                     no es de tu código: no lo arregles, entrega con `entregar --pedido {id} --commit {sha}`",
                    flujo.join(", ")
                ),
            }));
        }
        let corto: String = sha.chars().take(12).collect();
        return Err(format!(
            "[regla:seleccion] la selección de la entrega no quedó verde sobre {corto}: {}. \
             Corrige en este worktree, haz commit y repite `entregar --probar`; no es una ronda nueva",
            motivo.unwrap_or_default()
        ));
    }
    Ok(json!({
        "id": id, "sha": sha, "status": "seleccion-verde",
        "motivo": motivo.unwrap_or_else(|| {
            "selección verde registrada: el siguiente entregar la reutiliza".to_string()
        }),
    }))
}

/// The selection phases of `config`: the declared tree tests plus every
/// `gate_entrega` phase carrying `{seleccion}`. The quick phases are not
/// repeated here: `entregar` already ran them.
fn pasos_de_seleccion(config: &relay_config::proyecto::ProyectoConfig) -> Vec<String> {
    let mut pasos = delivery::tests_arbol_phases(config);
    if let Some(entrega) = config.gate_entrega.as_ref() {
        if let Ok(valor) = serde_json::to_value(entrega) {
            pasos.extend(
                delivery::phases(&valor)
                    .into_iter()
                    .filter(|p| p.contains(MARCA)),
            );
        }
    }
    pasos
}

/// The declared JUnit of `dir`: merged summary, per-test detail and the
/// first no-data notice. A known failure counts as seen, never as red.
fn leer_junit(
    dir: &Path,
    config: &relay_config::proyecto::ProyectoConfig,
) -> (Option<Summary>, Vec<TestDetail>, Option<String>) {
    let conocidos: BTreeSet<String> = config
        .fallos_conocidos
        .as_ref()
        .and_then(|f| std::fs::read_to_string(dir.join(f)).ok())
        .map(|t| {
            t.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut summary: Option<Summary> = None;
    let mut detail = Vec::new();
    let mut sin_dato: Option<String> = None;
    for rel in &config.junit {
        let ruta = dir.join(rel);
        match relay_gate::junit::parse_file(&ruta, config.topes.pt_test_max_s, &conocidos) {
            Ok((Some(s), _, _)) => summary = Some(relay_gate::resumen::merge(summary, &s)),
            Ok((None, aviso, _)) => {
                if sin_dato.is_none() {
                    sin_dato = aviso;
                }
            }
            Err(e) => {
                if sin_dato.is_none() {
                    sin_dato = Some(e.to_string());
                }
            }
        }
        let (d, _) = relay_gate::junit::read_details(&ruta);
        detail = relay_gate::resumen::merge_details(detail, &d);
    }
    (summary, detail, sin_dato)
}
