//! `relay dev_worktree linea podar-remotas|sincronizar` (RUST-66 paso 2, A2):
//! the first `dev_worktree` actions served natively. Same argv as
//! `scripts/cli/dev_worktree.py`: `linea <op> <root> [--linea N] [--completo]`.
//! Every other action still routes to Python with argv intact.

use relay_request::{lineas_remotas, lineas_sync};
use serde_json::Value;
use std::path::Path;

/// Native ops of `dev_worktree linea`.
const NATIVAS: &[&str] = &["podar-remotas", "sincronizar"];

/// Keys the Python CLI keeps in its short summary (`resumir`).
const CLAVES: &[&str] = &[
    "id",
    "status",
    "linea",
    "pr",
    "pr_head",
    "head",
    "commit",
    "sha",
    "integrado",
    "main",
    "branch",
    "project",
    "directory",
    "cwd",
    "motivo",
    "aviso",
    "avisos",
    "accion",
    "url",
    "nota",
    "borradas",
    "conservadas",
];

/// True when `relay dev_worktree <args>` is served here.
pub fn is_native(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("linea")
        && args.get(1).is_some_and(|op| NATIVAS.contains(&op.as_str()))
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].as_str())
}

/// The short summary of the Python CLI: known keys only, `estado`/`head`
/// aliases and strings capped at 400 chars, unless `--completo`.
fn resumir(valor: Value, completo: bool) -> Value {
    let Value::Object(m) = valor else {
        return valor;
    };
    if completo {
        return Value::Object(m);
    }
    let mut corto: serde_json::Map<String, Value> = m
        .into_iter()
        .filter(|(k, v)| CLAVES.contains(&k.as_str()) && !v.is_null())
        .map(|(k, v)| match v {
            Value::String(s) if s.chars().count() > 400 => (
                k,
                Value::String(format!("{}...", s.chars().take(397).collect::<String>())),
            ),
            v => (k, v),
        })
        .collect();
    for (alias, de) in [("estado", "status"), ("head", "pr_head")] {
        if !corto.contains_key(alias) {
            if let Some(v) = corto.get(de).cloned() {
                corto.insert(alias.to_string(), v);
            }
        }
    }
    Value::Object(corto)
}

pub fn run(args: &[String]) -> i32 {
    let op = args.get(1).map_or("", String::as_str);
    let posicionales: Vec<&String> = args[2..]
        .iter()
        .enumerate()
        .filter(|(i, a)| {
            !a.starts_with("--") && (*i == 0 || !matches!(args[2 + i - 1].as_str(), "--linea"))
        })
        .map(|(_, a)| a)
        .collect();
    let Some(root) = posicionales.first() else {
        eprintln!("uso: relay dev_worktree linea {op} <root> [--linea N] [--completo]");
        return 2;
    };
    let root = Path::new(root.as_str());
    let linea = flag(args, "--linea");
    let resultado = match op {
        "podar-remotas" => lineas_remotas::podar_remotas(root, linea),
        _ => match linea {
            Some(nombre) => lineas_sync::sincronizar_linea(root, nombre, false),
            None => Err("linea sincronizar requiere --linea".to_string()),
        },
    };
    match resultado {
        Ok(valor) => {
            let completo = args.iter().any(|a| a == "--completo");
            println!("{}", resumir(valor, completo));
            0
        }
        Err(e) => {
            eprintln!(
                "error: {e}\nNo retires manualmente la entrega. Usa el inbox registrado y \
                 conserva el error completo (sin ocultarlo con tail)."
            );
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_native, resumir};
    use serde_json::json;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn only_prune_and_sync_are_native() {
        assert!(is_native(&v(&["linea", "podar-remotas", "/g/inbox"])));
        assert!(is_native(&v(&[
            "linea",
            "sincronizar",
            "/g/inbox",
            "--linea",
            "x"
        ])));
        assert!(!is_native(&v(&["linea", "abrir", "/g/inbox"])));
        assert!(!is_native(&v(&["linea", "descartar", "/g/inbox"])));
        assert!(!is_native(&v(&["registrar-pr", "/g/inbox"])));
    }

    #[test]
    fn the_summary_keeps_known_keys_and_adds_aliases() {
        let largo = "x".repeat(500);
        let corto = resumir(
            json!({"status": "ok", "pr_head": "abc", "ruido": 1, "nota": largo, "pr": null}),
            false,
        );
        assert_eq!(corto["estado"], "ok");
        assert_eq!(corto["head"], "abc");
        assert!(corto.get("ruido").is_none() && corto.get("pr").is_none());
        assert_eq!(corto["nota"].as_str().map(|s| s.chars().count()), Some(400));
        assert_eq!(resumir(json!({"ruido": 1}), true), json!({"ruido": 1}));
    }
}
