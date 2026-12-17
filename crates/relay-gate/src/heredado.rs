//! MERGE-ROJO-DE-BASE (owner, 2026-12-02): a fusion F whose every red test
//! also fails on its base passes; the merge does not break main, main was
//! already broken. Ports `runner.fallan_en_base` and `rojos_heredados`.
//! Fail-closed: anything unclear is `None` and the caller rejects.

use crate::atribucion::{clave, rojos_en, Pedido};
use crate::delivery::{full, FullRequest};
use crate::tree::{Disco, State};
use relay_git::arbol::Git;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// The attribution contract of `project` for tests run on `base`, with the
/// disk measurement of the runs it makes.
pub fn pedido(
    project: &Path,
    gestion: &Path,
    tool: &Path,
    base: &str,
    tests: &[String],
    disco: Disco,
) -> Result<Pedido, String> {
    let c = relay_config::proyecto::leer(project).map_err(|e| e.to_string())?;
    Ok(Pedido {
        project: project.into(),
        gestion: gestion.into(),
        tool: tool.into(),
        base: base.into(),
        tests: tests.to_vec(),
        rojo: c.rojo.clone(),
        tests_glob: c.tests_glob.clone().unwrap_or_default(),
        junit: c.junit.clone(),
        state: State::from_config(c.estado.as_ref()).map_err(|e| e.to_string())?,
        timeout_s: c.topes.gate_tope_s,
        disco,
    })
}

/// Failures of the full rows of tree `arbol` in the book, or `None` without one.
pub fn fallos_del_libro(gestion: &Path, arbol: &str) -> Option<BTreeSet<String>> {
    // FUENTE-UNICA-S8: `modo` is the generated column of the gate event
    // row; the query filters by it in the store.
    let filas: Vec<Value> = relay_log::gate::rows_for_modo(gestion, "completa")
        .into_iter()
        .filter(|f| f["tree"] == arbol && f["fallos"].is_array())
        .collect();
    (!filas.is_empty()).then(|| {
        let nombres = filas
            .iter()
            .flat_map(|f| f["fallos"].as_array().into_iter().flatten());
        nombres.filter_map(Value::as_str).map(clave).collect()
    })
}

/// Reds that also fail on the base: the book row of its tree, else only the
/// named tests run there, else the full gate of the base and its row.
pub fn fallan_en_base(p: &Pedido, git: &dyn Git) -> Option<BTreeSet<String>> {
    let tests: Vec<String> = p
        .tests
        .iter()
        .filter(|t| !t.trim().is_empty())
        .cloned()
        .collect();
    if tests.is_empty() {
        return None;
    }
    let arbol = git
        .correr(&p.project, &["rev-parse", &format!("{}^{{tree}}", p.base)])
        .ok()?;
    if let Some(fallos) = fallos_del_libro(&p.gestion, arbol.trim()) {
        return Some(fallos);
    }
    if let Ok(rojos) = rojos_en(p, &tests, git) {
        return Some(rojos.iter().map(|t| clave(t)).collect());
    }
    let req = FullRequest {
        project: p.project.clone(),
        gestion: p.gestion.clone(),
        head: p.base.clone(),
        ticket: None,
        pr: None,
        gate_base: Some(p.base.clone()),
        class: "mejora".into(),
        wait_s: 0.0,
        stage: Some("mergear".into()),
        reason: None,
        regate: None,
        sha_dev: None,
        // The base run judges main's own tree; no merge seal applies.
        candados_ok: None,
        seleccion_desde: None,
        disco: p.disco,
    };
    let _ = full(&req, git, &p.tool);
    fallos_del_libro(&p.gestion, arbol.trim())
}

/// The red tests of a fusion when every one also fails on the base; `None`
/// when one is new, the base run was inconclusive or there are no tests.
#[must_use]
pub fn heredados(tests: &[String], en_base: Option<&BTreeSet<String>>) -> Option<Vec<String>> {
    let en_base = en_base?;
    let todos = !tests.is_empty() && tests.iter().all(|t| en_base.contains(&clave(t)));
    todos.then(|| tests.to_vec())
}

/// Partition boundary violations into inherited (already on the base) and
/// new ones (DELIVER-NATIVE-UNBLOCK C1): the same contract as [`heredados`]
/// for test reds. A violation set that is a subset of the base's passes —
/// the delivery notes the inherited ones in the receipt instead of
/// rejecting; any new violation rejects. Empty violations pass with
/// nothing inherited.
#[must_use]
pub fn conciliar(violaciones: &[String], en_base: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    let mut heredadas = Vec::new();
    let mut nuevas = Vec::new();
    for v in violaciones {
        if en_base.contains(v) {
            heredadas.push(v.clone());
        } else {
            nuevas.push(v.clone());
        }
    }
    (heredadas, nuevas)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn every_red_must_fail_on_the_base_to_be_inherited() {
        let rojos: Vec<String> = (0..5)
            .map(|i| format!("unit.m.test_{i}.Caso > test_{i}"))
            .collect();
        // A bounded runner names `test_x.Clase.t` and `t (param)`: the same test.
        let mut base: BTreeSet<String> = rojos[1..].iter().map(|t| clave(t)).collect();
        base.insert(clave("test_0.Caso.test_0 (comando='x')"));
        assert_eq!(heredados(&rojos, Some(&base)), Some(rojos.clone()));
        // A fifth red the notice did not cite, green on the base: new, rejected.
        base.remove(&clave(&rojos[4]));
        assert_eq!(heredados(&rojos, Some(&base)), None);
        assert_eq!(heredados(&rojos, None), None, "no results on the base");
        assert_eq!(heredados(&[], Some(&base)), None);
        // Language-agnostic: a cargo red counts like a Python one.
        let cargo = vec!["relay-core::legacy > cubre_todos".to_string()];
        let en_base = cargo.iter().map(|t| clave(t)).collect();
        assert_eq!(heredados(&cargo, Some(&en_base)), Some(cargo));
    }

    #[test]
    fn the_book_row_of_the_base_tree_answers_without_running() {
        let tmp = tempfile::tempdir().unwrap();
        let fila =
            |t: &str, m: &str| serde_json::json!({"tree": t, "modo": m, "fallos": ["a.b.c"]});
        relay_log::gate::record_at(tmp.path(), &fila("T1", "completa")).unwrap();
        relay_log::gate::record_at(tmp.path(), &fila("T2", "incremental")).unwrap();
        assert_eq!(fallos_del_libro(tmp.path(), "T1").unwrap().len(), 1);
        assert_eq!(fallos_del_libro(tmp.path(), "T2"), None);
    }
}
