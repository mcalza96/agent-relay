//! The user text of a message as the opencode store keeps it.

/// The user text of a stored message: a non-empty `text` wins, an empty one
/// falls back to the `content` parts, and non-JSON reads as the raw row.
#[must_use]
pub(crate) fn texto_usuario(datos: &str) -> String {
    if datos.is_empty() {
        return String::new();
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(datos) else {
        return datos.to_string();
    };
    if let Some(t) = v.get("text").and_then(|t| t.as_str()) {
        if !t.is_empty() {
            return t.to_string();
        }
    }
    v.get("content")
        .and_then(|c| c.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod pruebas {
    use super::texto_usuario;

    #[test]
    fn stored_user_text_reads_text_then_content_parts() {
        assert_eq!(
            texto_usuario(r#"{"text":"hola","content":[{"text":"x"}]}"#),
            "hola"
        );
        assert_eq!(
            texto_usuario(r#"{"text":"","content":[{"text":"a"},{"text":"b"},7]}"#),
            "ab"
        );
        assert_eq!(texto_usuario("plain prompt"), "plain prompt");
        assert_eq!(texto_usuario("[1,2]"), "");
        assert_eq!(texto_usuario("{}"), "");
    }
}
