//! Machine and global views: entry points over photo JSON.
#![forbid(unsafe_code)]

use super::format::format_num;
use super::machine::{block_machine, project_rows};
use super::machine_table::block_machine_table;
use super::roles::block_roles;
use crate::style::{self, Mode};
use serde_json::Value;

/// Machine view: table plus projects, without roles.
pub fn render_machine(
    foto: &Value,
    width: usize,
    mode: Option<Mode>,
    hora: &str,
    cada: f64,
) -> String {
    let width = width.max(24);
    let mut lineas: Vec<String> = block_machine(foto.get("maquina").unwrap_or(&Value::Null), mode)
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
        None,
        None,
    ));
    lineas.push(String::new());
    let cpu_ms = foto
        .get("costo")
        .and_then(|c| c.get("cpu_ms"))
        .unwrap_or(&Value::Null);
    lineas.push(style::cut(
        &style::paint(
            &format!(
                "relay panel · máquina · {hora} · refresco {} s · {} ms CPU",
                format_num(&Value::from(
                    foto.get("costo")
                        .and_then(|c| c.get("cada_s"))
                        .and_then(Value::as_f64)
                        .unwrap_or(cada)
                )),
                format_num(cpu_ms),
            ),
            None,
            false,
            true,
            mode,
        ),
        width,
        mode,
    ));
    lineas.join("\n").trim_end().to_string()
}

/// Global view: machine table, projects and compact roles.
pub fn render_global(
    foto: &Value,
    width: usize,
    mode: Option<Mode>,
    seleccion: usize,
    abierta: Option<usize>,
    gates: &Value,
) -> String {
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
        Some(seleccion),
        abierta,
    ));
    lineas.extend(block_roles(foto, width, mode, seleccion, abierta));
    lineas.join("\n").trim_end().to_string()
}
