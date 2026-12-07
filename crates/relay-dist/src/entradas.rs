//! Installed entries stay canonical (RUST-56): one batch check per delivery.
//!
//! The delivery gate compares every installed entry against its canonical
//! content; doing it entry by entry would spawn one bridge process per file.
//! [`atender`] answers a single `skill.vigentes` call for the whole batch.

use serde_json::{json, Value};

/// Whether an entry matches its canonical content.
///
/// Project entries (`AGENTS.md`, `CLAUDE.md`) only carry the pointer line;
/// every other entry compares whole-trimmed.
#[must_use]
pub fn entrada_vigente(
    texto: Option<&str>,
    contenido: &str,
    es_proyecto: bool,
    puntero: &str,
) -> bool {
    let Some(texto) = texto else { return false };
    if es_proyecto {
        return texto.lines().any(|l| l.trim() == puntero.trim());
    }
    texto.trim() == contenido.trim()
}

/// Serves the `skill.vigentes` bridge call; `Err` is a usage error.
pub fn atender(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "skill: la carga trae {\"op\": …}".to_string())?;
    match op {
        "skill.vigentes" => {
            let puntero = super::skill::texto_de(payload, "puntero");
            let items: Vec<bool> = payload
                .get("items")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|it| {
                            entrada_vigente(
                                it.get("texto").and_then(Value::as_str),
                                &super::skill::texto_de(it, "contenido"),
                                it.get("es_proyecto")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                                &puntero,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({"vigentes": items}))
        }
        _ => Err(format!("skill: op desconocida ({op})")),
    }
}
