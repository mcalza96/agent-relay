//! Global view: entry point over photo JSON.
#![forbid(unsafe_code)]

use super::machine::project_rows;
use super::machine_table::block_machine_table;
use crate::style::{self, Mode};
use serde_json::Value;

/// Global view: machine table and projects.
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
    lineas.join("\n").trim_end().to_string()
}
