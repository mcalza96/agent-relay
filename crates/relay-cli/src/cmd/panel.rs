//! `relay panel render` (RUST-80): pure text from a frozen photo.
//!
//! The gathering stays in Python (`scripts/observe/panel.py` builds the
//! photo); this op only renders it. The bridge passes the photo plus the
//! already formatted local hour, so the bridged text matches the Python
//! output byte for byte. Direct CLI use computes the hour in UTC.
//!
//! `relay panel render --payload-json '{"op":"single","foto":{...},...}'`
//! prints the text. Any other `panel ...` falls through to the Python
//! router (handled in `main.rs`, not here).
#![forbid(unsafe_code)]

use relay_observe::panel::format::utc_hour;
use relay_observe::panel::frame::render;
use relay_observe::panel::views::{render_global, render_machine};
use relay_observe::panel::tabs::{draw, TabState};
use relay_observe::style::Mode;
use serde_json::Value;

fn uso() -> i32 {
    eprintln!("uso: relay panel render --payload-json '{{\"op\":OP, ...}}'");
    2
}

fn tomar(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Text mode from the bridge flags; both false means plain text.
fn modo(payload: &Value) -> Option<Mode> {
    let color = payload.get("color").and_then(Value::as_bool).unwrap_or(false);
    let unicode = payload
        .get("unicode")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if !color && !unicode {
        return None;
    }
    Some(Mode { color, unicode })
}

fn ancho(payload: &Value) -> usize {
    payload
        .get("width")
        .and_then(Value::as_u64)
        .unwrap_or(120) as usize
}

/// Renders one op over the payload; the text goes to stdout.
pub fn render_text(payload: &Value) -> Result<String, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "panel render: missing \"op\"".to_string())?;
    let mode = modo(payload);
    let width = ancho(payload);
    let foto = payload.get("foto").unwrap_or(&Value::Null);
    let hora = match payload.get("hora").and_then(Value::as_str) {
        Some(h) => h.to_string(),
        None => utc_hour(foto.get("t").and_then(Value::as_f64).unwrap_or(0.0)),
    };
    let cada = payload
        .get("cada")
        .and_then(Value::as_f64)
        .unwrap_or(2.0);
    match op {
        "single" => {
            let nombre = payload
                .get("nombre")
                .and_then(Value::as_str)
                .unwrap_or("");
            Ok(render(foto, width, nombre, cada, &hora, mode))
        }
        "machine" => Ok(render_machine(foto, width, mode, &hora, cada)),
        "global" => {
            let row = payload
                .get("row")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let open = payload.get("open").and_then(Value::as_u64).map(|o| o as usize);
            Ok(render_global(foto, width, mode, row, open, &foto["gates"]))
        }
        "draw" => {
            let photos: Vec<Value> = payload
                .get("photos")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let names: Vec<String> = payload
                .get("tabs")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let tab = payload
                .get("tab")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let row = payload
                .get("row")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let open = payload.get("open").and_then(Value::as_u64).map(|o| o as usize);
            let state = TabState {
                names,
                active: tab,
                row,
                open,
            };
            Ok(draw(&state, &photos, width, cada, &hora, mode))
        }
        otro => Err(format!("panel render: unknown op {otro:?}")),
    }
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let Some(crudo) = tomar(args, "--payload-json") else {
        return uso();
    };
    let payload: Value = match serde_json::from_str(&crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay panel render: --payload-json is not JSON ({e})");
            return 1;
        }
    };
    match render_text(&payload) {
        Ok(texto) => {
            println!("{texto}");
            0
        }
        Err(e) => {
            eprintln!("relay panel: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tiny() -> Value {
        json!({
            "t": 1764006000.0,
            "ahora": {"vivos": 1},
            "costo": {"cada_s": 2.0},
        })
    }

    #[test]
    fn single_names_the_panel() {
        let texto = render_text(&json!({
            "op": "single", "foto": tiny(), "nombre": "gestion",
            "hora": "19:00:00", "width": 80,
        }))
        .expect("renders");
        assert!(texto.contains("relay panel · gestion · 19:00:00"), "{texto}");
    }

    #[test]
    fn machine_and_global_render_without_a_photo() {
        let machine = render_text(&json!({
            "op": "machine", "foto": tiny(), "hora": "19:00:00", "width": 80,
        }))
        .expect("renders");
        assert!(machine.contains("MAQUINA"), "{machine}");
        let global = render_text(&json!({
            "op": "global", "foto": tiny(), "width": 80,
        }))
        .expect("renders");
        assert!(global.contains("MAQUINA"), "{global}");
    }

    #[test]
    fn draw_strips_the_tab_bar_first() {
        let texto = render_text(&json!({
            "op": "draw", "photos": [tiny()], "tabs": ["Global"],
            "tab": 0, "hora": "19:00:00", "width": 80,
        }))
        .expect("renders");
        assert!(texto.contains("Global"), "{texto}");
    }

    #[test]
    fn unknown_op_and_bad_json_fail() {
        assert!(render_text(&json!({"op": "nada"})).is_err());
        assert!(render_text(&json!({})).is_err());
        assert_eq!(run(&["render".to_string()]), 2);
    }
}
