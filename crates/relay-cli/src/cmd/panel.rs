//! `relay panel render` (RUST-80): text and summaries from frozen photos.
//!
//! Gathering stays in Python (`scripts/observe/panel.py` builds the photo
//! with `pulso` until RUST-81); every decision over the photo lives here.
//! The bridge (`panel.py`) passes the photo plus the already formatted
//! local hour, so the bridged text matches the Python output byte for byte.
//! Direct CLI use computes the hour in UTC.
//!
//! `relay panel render --payload-json '{"op":OP, ...}'` prints the text.
//! With `"puente": true` (the Python bridge via `rust_puente.llamar`) it
//! prints one JSON object instead (`{"texto": ...}`, `{"lineas": ...}`
//! or the op value), so the bridge never parses rendered text.
//! Any other `panel ...` falls through to the Python router (handled in
//! `main.rs`, not here).
//!
//! Ops over `foto` (render): `single`, `machine`, `global`, `draw`,
//! `ahora`, `devs`, `roles-bloque`, `barra`.
//! Ops over photos (summaries): `resumen`, `maquina`, `ahora-vivo`.
//! State: `cambiar` applies one key to a tab state without reading.
#![forbid(unsafe_code)]

use relay_observe::panel::format::utc_hour;
use relay_observe::panel::frame::render;
use relay_observe::panel::roles::block_roles;
use relay_observe::panel::single::{block_devs, block_now};
use relay_observe::panel::summary::{ahora_vivo, foto_maquina, resumen};
use relay_observe::panel::tabs::{draw, tab_bar, TabState};
use relay_observe::panel::views::{render_global, render_machine};
use relay_observe::style::Mode;
use serde_json::{json, Value};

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

/// Text mode from the bridge: an explicit `"modo"` object wins; without it
/// the legacy top-level flags apply (both false means plain text).
fn modo(payload: &Value) -> Option<Mode> {
    if let Some(m) = payload.get("modo") {
        if m.is_null() {
            return None;
        }
        return Some(Mode {
            color: m.get("color").and_then(Value::as_bool).unwrap_or(false),
            unicode: m.get("unicode").and_then(Value::as_bool).unwrap_or(true),
        });
    }
    let color = payload
        .get("color")
        .and_then(Value::as_bool)
        .unwrap_or(false);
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
    payload.get("width").and_then(Value::as_u64).unwrap_or(120) as usize
}

fn hora_de(payload: &Value, foto: &Value) -> String {
    match payload.get("hora").and_then(Value::as_str) {
        Some(h) => h.to_string(),
        None => utc_hour(foto.get("t").and_then(Value::as_f64).unwrap_or(0.0)),
    }
}

fn cada(payload: &Value) -> f64 {
    payload.get("cada").and_then(Value::as_f64).unwrap_or(2.0)
}

fn estado_tab(payload: &Value) -> TabState {
    TabState {
        names: payload
            .get("nombres")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        active: payload.get("activa").and_then(Value::as_u64).unwrap_or(0) as usize,
        row: payload.get("fila").and_then(Value::as_u64).unwrap_or(0) as usize,
        open: payload
            .get("abierta")
            .and_then(Value::as_u64)
            .map(|o| o as usize),
    }
}

/// Renders one op over the payload; the JSON value goes to stdout in
/// bridge mode (`"puente": true`) so the bridge never parses text.
pub fn render_text(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "panel render: missing \"op\"".to_string())?;
    let mode = modo(payload);
    let width = ancho(payload);
    let foto = payload.get("foto").unwrap_or(&Value::Null);
    let hora = hora_de(payload, foto);
    let cada_s = cada(payload);
    match op {
        "single" => {
            let nombre = payload.get("nombre").and_then(Value::as_str).unwrap_or("");
            Ok(json!({"texto": render(foto, width, nombre, cada_s, &hora, mode)}))
        }
        "machine" => Ok(json!({"texto": render_machine(foto, width, mode, &hora, cada_s)})),
        "global" => {
            let row = payload.get("row").and_then(Value::as_u64).unwrap_or(0) as usize;
            let open = payload
                .get("open")
                .and_then(Value::as_u64)
                .map(|o| o as usize);
            Ok(json!({"texto": render_global(foto, width, mode, row, open, &foto["gates"])}))
        }
        "draw" => {
            let photos: Vec<Value> = payload
                .get("photos")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let state = estado_tab(payload);
            Ok(json!({"texto": draw(&state, &photos, width, cada_s, &hora, mode)}))
        }
        "ahora" => Ok(json!({"lineas": block_now(foto, mode)})),
        "devs" => Ok(json!({"lineas": block_devs(foto, mode, width)})),
        "roles-bloque" => {
            let row = payload.get("row").and_then(Value::as_u64).unwrap_or(0) as usize;
            let open = payload
                .get("open")
                .and_then(Value::as_u64)
                .map(|o| o as usize);
            Ok(json!({"lineas": block_roles(foto, width, mode, row, open)}))
        }
        "barra" => {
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
            let tab = payload.get("tab").and_then(Value::as_u64).unwrap_or(0) as usize;
            Ok(json!({"texto": tab_bar(&names, tab, width, mode)}))
        }
        "resumen" => {
            let detalle = payload.get("detalle").unwrap_or(&Value::Null);
            let tope = payload.get("tope").unwrap_or(&Value::Null);
            let prs = payload.get("prs").and_then(Value::as_u64).unwrap_or(0);
            Ok(json!({"proyecto": resumen(detalle, tope, prs)}))
        }
        "maquina" => {
            let detalles: Vec<Value> = payload
                .get("detalles")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let tope = payload.get("tope").unwrap_or(&Value::Null);
            let foto = foto_maquina(&detalles, tope);
            Ok(json!({
                "proyectos": foto["proyectos"],
                "roles": foto["roles"],
                "gates": foto["gates"],
                "mes": foto["mes"],
                "lineas": foto["lineas"],
            }))
        }
        "ahora-vivo" => {
            let carga = payload.get("carga").unwrap_or(&Value::Null);
            let medido = payload.get("medido").unwrap_or(&Value::Null);
            let vivos = payload.get("vivos").and_then(Value::as_f64);
            let suites = payload.get("suites").and_then(Value::as_f64);
            Ok(json!({"carga": ahora_vivo(carga, medido, vivos, suites)}))
        }
        "cambiar" => {
            let mut state = estado_tab(payload);
            let proyectos = payload
                .get("proyectos")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let roles = payload.get("roles").and_then(Value::as_u64).unwrap_or(0) as usize;
            let foto = json!({
                "proyectos": vec![Value::Null; proyectos],
                "roles": vec![Value::Null; roles],
            });
            let tecla = payload.get("tecla").and_then(Value::as_str).unwrap_or("");
            let salir = state.press(tecla, &foto);
            Ok(json!({
                "activa": state.active,
                "fila": state.row,
                "abierta": state.open,
                "salir": salir,
            }))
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
        Ok(valor) => {
            if payload
                .get("puente")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                println!("{valor}");
            } else if let Some(texto) = valor.get("texto").and_then(Value::as_str) {
                println!("{texto}");
            } else {
                println!("{valor}");
            }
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

    fn texto(payload: &Value) -> String {
        render_text(payload)
            .expect("renders")
            .get("texto")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    #[test]
    fn single_names_the_panel() {
        let texto = texto(&json!({
            "op": "single", "foto": tiny(), "nombre": "gestion",
            "hora": "19:00:00", "width": 80,
        }));
        assert!(
            texto.contains("relay panel · gestion · 19:00:00"),
            "{texto}"
        );
    }

    #[test]
    fn machine_and_global_render_without_a_photo() {
        let machine = texto(&json!({
            "op": "machine", "foto": tiny(), "hora": "19:00:00", "width": 80,
        }));
        assert!(machine.contains("MAQUINA"), "{machine}");
        let global = texto(&json!({
            "op": "global", "foto": tiny(), "width": 80,
        }));
        assert!(global.contains("MAQUINA"), "{global}");
    }

    #[test]
    fn draw_strips_the_tab_bar_first() {
        let texto = texto(&json!({
            "op": "draw", "photos": [tiny()], "nombres": ["Global"],
            "hora": "19:00:00", "width": 80,
        }));
        assert!(texto.contains("Global"), "{texto}");
    }

    #[test]
    fn unknown_op_and_bad_json_fail() {
        assert!(render_text(&json!({"op": "nada"})).is_err());
        assert!(render_text(&json!({})).is_err());
        assert_eq!(run(&["render".to_string()]), 2);
    }

    #[test]
    fn piezas_devuelven_lineas_y_estado() {
        let ahora = render_text(&json!({"op": "ahora", "foto": tiny()})).expect("ahora");
        assert!(ahora.get("lineas").and_then(Value::as_array).is_some());
        let barra = texto(&json!({
            "op": "barra", "tabs": ["Global", "a"], "tab": 1, "width": 120,
            "modo": {"color": false, "unicode": false},
        }));
        assert!(barra.contains("[2 a]"), "{barra}");
        let cambio = render_text(&json!({
            "op": "cambiar", "nombres": ["Global", "a"], "activa": 0,
            "fila": 0, "proyectos": 0, "roles": 1, "tecla": "↓",
        }))
        .expect("cambiar");
        assert_eq!(cambio["fila"], json!(1));
        assert_eq!(cambio["salir"], json!(false));
        let sale = render_text(&json!({
            "op": "cambiar", "nombres": ["Global"], "activa": 0,
            "fila": 0, "proyectos": 0, "roles": 0, "tecla": "q",
        }))
        .expect("salir");
        assert_eq!(sale["salir"], json!(true));
    }
}
