//! `relay observar` (RUST-84C): derivación de indicadores y devs.
//!
//! Modo puente solamente (como `pulso`): el puente Python reúne cada fuente
//! una vez y llama con un JSON por op (`indicadores`, `fila`,
//! `gates-resumen`, `dev-filas`, `dev-tabla`, `tokens-dif`). Siempre imprime
//! un objeto JSON para que el puente nunca parsee texto renderizado.
#![forbid(unsafe_code)]

use relay_observe::observar::ejecutar_op;
use serde_json::Value;

fn uso() -> i32 {
    eprintln!(
        "uso: relay observar <indicadores|fila|gates-resumen|dev-filas|dev-tabla|tokens-dif> --payload-json '{{...}}'"
    );
    2
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if !matches!(
        sub,
        "indicadores" | "fila" | "gates-resumen" | "dev-filas" | "dev-tabla" | "tokens-dif"
    ) {
        eprintln!(
            "uso: relay observar <indicadores|fila|gates-resumen|dev-filas|dev-tabla|tokens-dif> --payload-json '{{...}}'"
        );
        return 2;
    }
    let crudo = match args
        .iter()
        .position(|a| a == "--payload-json")
        .and_then(|i| args.get(i + 1))
    {
        Some(c) => c,
        None => return uso(),
    };
    let mut payload: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay observar: --payload-json is not JSON ({e})");
            return 1;
        }
    };
    if payload.get("op").is_none() {
        payload["op"] = Value::from(sub);
    }
    match ejecutar_op(&payload) {
        Ok(valor) => {
            println!("{valor}");
            0
        }
        Err(e) => {
            eprintln!("relay observar: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn unknown_op_fails() {
        assert!(ejecutar_op(&json!({"op": "nada"})).is_err());
        assert!(ejecutar_op(&json!({})).is_err());
        assert_eq!(run(&a(&["ayuda"])), 2);
        assert_eq!(run(&a(&["indicadores"])), 2);
    }

    #[test]
    fn sub_names_the_op() {
        let v = ejecutar_op(&json!({"op": "tokens-dif", "ts": 1.0, "intervalo": 600.0, "ahora_iso": "2026-11-30T11:10:00-03:00"}))
            .expect("tokens-dif");
        assert_eq!(v["escribir"], json!(true));
    }
}
