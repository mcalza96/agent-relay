//! Global view: entry point over photo JSON.
#![forbid(unsafe_code)]

use super::machine::project_rows;
use super::machine_table::block_machine_table;
use super::prs::block_prs;
use super::roles::block_roles;
use crate::style::{self, Mode};
use serde_json::Value;

/// Global view: machine table, projects and compact roles.
pub fn render_global(foto: &Value, width: usize, mode: Option<Mode>, gates: &Value) -> String {
    let width = width.max(24);
    let mut lineas: Vec<String> = block_machine_table(
        foto.get("maquina").unwrap_or(&Value::Null),
        width,
        mode,
        gates,
    )
    .into_iter()
    .map(|x| style::cut(&x, width, mode))
    .collect();
    lineas.extend(project_rows(
        &foto
            .get("proyectos")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        width,
        mode,
    ));
    lineas.extend(block_linea(foto, width, mode));
    lineas.extend(block_roles(foto, width, mode));
    lineas.extend(block_prs(foto, width, mode));
    lineas.join("\n").trim_end().to_string()
}

/// Una fila de línea (METRICAS-LINEA): la estación de `trabajo` con más
/// horas en las últimas 24 h. Sin clave `linea` no pinta nada (las fotos
/// viejas no cambian).
fn block_linea(foto: &Value, width: usize, mode: Option<Mode>) -> Vec<String> {
    let Some(l) = foto.get("linea") else {
        return Vec::new();
    };
    if let Some(h) = l.get("horas").and_then(Value::as_f64) {
        let e = l.get("estacion").and_then(Value::as_str).unwrap_or("?");
        return vec![style::cut(
            &format!("LINEA {e} {h:.2} h (24 h)"),
            width,
            mode,
        )];
    }
    if let Some(m) = l.get("sin_dato").and_then(Value::as_str) {
        return vec![style::cut(&format!("LINEA sin dato: {m}"), width, mode)];
    }
    Vec::new()
}
