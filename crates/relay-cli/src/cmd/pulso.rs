//! `relay pulso foto|revisor-ab|salud|estado` (RUST-81): derivation over drained inputs.
//!
//! Gathering (log cursors, mailbox, receipts, gate queue, ports, git) stays
//! in the `pulse.py` bridge; every decision over the drained events lives in
//! `relay-observe::pulso`. The bridge calls here with one JSON payload per
//! op carrying explicit epochs, thresholds and prices, so this command never
//! reads the clock, the environment or the filesystem.
//!
//! `relay pulso <op> --payload-json '{"op":OP, ...}'` prints the result.
//! With `"puente": true` (the Python bridge via `rust_puente.llamar`) it
//! prints one JSON object, so the bridge never parses rendered text.
//!
//! Ops: `foto` (full photo), `revisor-ab` (reviewer A/B), `salud` (health
//! line), `estado` (role-status lines), `tope` (next-interval factor).
#![forbid(unsafe_code)]

use crate::pulso_vistas::{estado, revisor_ab, salud, tope};
use relay_observe::pulso::{foto::foto, roles::sesiones};
use serde_json::{json, Value};

fn uso() -> i32 {
    eprintln!(
        "uso: relay pulso <foto|revisor-ab|salud|estado|tope> --payload-json '{{\"op\":OP, ...}}'"
    );
    2
}

pub(crate) fn tomar(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// One photo plus the views the panel slices from the same payload (one
/// bridge crossing per refresh): `tope` always; `salud` and `revisor_ab`
/// when the bridge drained their inputs (`salud_in` / `revisor_in`).
fn foto_con_vistas(payload: &Value) -> Value {
    let mut f = foto(payload);
    f["tope"] = json!({"factor": tope(&f)});
    if let Some(entrada) = payload.get("salud_in") {
        f["salud"] = json!({"texto": salud(entrada)});
    }
    if let Some(entrada) = payload.get("revisor_in") {
        f["revisor_ab"] = revisor_ab(entrada);
    }
    f
}

/// Renders one op over the payload; the JSON value goes to stdout in
/// bridge mode (`"puente": true`) so the bridge never parses text.
pub fn ejecutar_op(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "pulso: missing \"op\"".to_string())?;
    match op {
        "foto" => Ok(foto_con_vistas(payload)),
        "revisor-ab" => Ok(revisor_ab(payload)),
        "salud" => Ok(json!({"texto": salud(payload)})),
        "estado" => Ok(json!({"texto": estado(payload)})),
        "tope" => {
            let foto_v = payload.get("foto").unwrap_or(&Value::Null);
            Ok(json!({"factor": tope(foto_v)}))
        }
        "sesiones" => Ok(sesiones(payload.get("muestra").unwrap_or(&Value::Null))),
        otro => Err(format!("pulso: unknown op {otro:?}")),
    }
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if !matches!(
        sub,
        "foto" | "revisor-ab" | "salud" | "estado" | "tope" | "sesiones"
    ) {
        eprintln!("uso: relay pulso <foto|revisor-ab|salud|estado|tope|sesiones> --payload-json '{{...}}'");
        return 2;
    }
    let Some(crudo) = tomar(args, "--payload-json") else {
        return uso();
    };
    let mut payload: Value = match serde_json::from_str(&crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay pulso: --payload-json is not JSON ({e})");
            return 1;
        }
    };
    if payload.get("op").is_none() {
        payload["op"] = Value::from(sub);
    }
    match ejecutar_op(&payload) {
        Ok(valor) => {
            if payload
                .get("puente")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                println!("{valor}");
            } else if let Some(texto) = valor.get("texto").and_then(Value::as_str) {
                print!("{texto}");
            } else {
                println!("{valor}");
            }
            0
        }
        Err(e) => {
            eprintln!("relay pulso: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn salud_y_tope_sin_datos() {
        let linea = salud(
            &json!({"gates_corriendo": 1, "gates_espera": 2, "vivos": 3, "cupo": 4, "lanzables": 0}),
        );
        assert!(linea.contains("1 corriendo 2 en espera"), "{linea}");
        assert!(linea.contains("sin pasada"), "{linea}");
        assert_eq!(tope(&json!({"relojes": [{"excedido": true}]})), 2);
        assert_eq!(tope(&json!({"relojes": []})), 1);
    }

    #[test]
    fn estado_pm_y_firmas() {
        let pm = estado(
            &json!({"rol": "pm", "salud": "salud: x", "pm": ["a", "b"], "root": "/r", "gestion": "/g"}),
        );
        assert!(pm.contains("salud: x"), "{pm}");
        let vacio = estado(
            &json!({"rol": "po", "salud": "s", "firmas": [], "decisiones": [], "autorizaciones": [], "root": "", "gestion": ""}),
        );
        assert!(vacio.contains("firmas: ninguna"), "{vacio}");
        assert!(vacio.contains("decisiones: ninguna"), "{vacio}");
    }

    #[test]
    fn foto_minima_tiene_esquema() {
        let f = ejecutar_op(&json!({"op": "foto"})).expect("foto");
        assert_eq!(f["esquema"], json!(1));
    }

    #[test]
    fn foto_trae_tope_salud_y_revisor_en_un_cruce() {
        let sin = ejecutar_op(&json!({"op": "foto"})).expect("foto");
        assert_eq!(sin["tope"]["factor"], json!(1));
        assert!(sin.get("salud").is_none() && sin.get("revisor_ab").is_none());
        let con = ejecutar_op(&json!({
            "op": "foto",
            "salud_in": {"gates_corriendo": 1, "gates_espera": 2, "vivos": 3, "cupo": 4, "lanzables": 0},
            "revisor_in": {"entradas": [], "recibos": {}, "grupos": {}, "tokens_buzon": {}, "rojos": []},
        }))
        .expect("foto");
        assert!(con["salud"]["texto"]
            .as_str()
            .unwrap()
            .contains("1 corriendo 2 en espera"));
        assert!(con["revisor_ab"].is_object());
    }

    #[test]
    fn unknown_op_fails() {
        assert!(ejecutar_op(&json!({"op": "nada"})).is_err());
        assert!(ejecutar_op(&json!({})).is_err());
        assert_eq!(run(&["ayuda".to_string()]), 2);
    }
}
