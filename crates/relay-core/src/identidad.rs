//! Agent identity: the token relay mints and the provider-id lineage.
//!
//! A harness session id is an attribute of a conversation, not the agent:
//! `/clear` (claude), a rotation or a relaunch gives a new id. The token
//! travels in the agent's environment ([`VARIABLE`]) and survives all three,
//! so the registries index by it and keep the provider ids as a lineage
//! (the `clearedInto` chain Orca keeps, IDENTIDAD-AGENTE).

use crate::entorno::Entorno;

/// Environment variable carrying the token relay minted for this agent.
pub const VARIABLE: &str = "AGENT_RELAY_AGENTE";

/// Marker a session title carries when the harness runs many sessions in
/// one process and the environment cannot be per session (opencode serve):
/// `PM-x · agente:<token>`. The first word stays the mailbox.
pub const MARCA_TITULO: &str = "agente:";

/// The token of this environment, trimmed; blank or malformed reads as none.
#[must_use]
pub fn token_de(env: &dyn Entorno) -> Option<String> {
    env.var(VARIABLE)
        .map(|v| v.trim().to_string())
        .filter(|v| token_valido(v))
}

/// A token is a non-empty run of word characters, `-` and `_` (the shape
/// relay mints: `ses_<hex>` or a UUID); anything else is ignored.
#[must_use]
pub fn token_valido(token: &str) -> bool {
    let t = token.trim();
    !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// Appends the title marker for `token`, preserving the mailbox prefix.
#[must_use]
pub fn titulo_con_token(titulo: &str, token: &str) -> String {
    if token.is_empty() || titulo.contains(MARCA_TITULO) {
        return titulo.to_string();
    }
    format!("{titulo} · {MARCA_TITULO}{token}")
}

/// Token carried by a session title (`... agente:<token>`), if any.
#[must_use]
pub fn token_del_titulo(titulo: &str) -> Option<String> {
    let i = titulo.find(MARCA_TITULO)?;
    let resto = &titulo[i + MARCA_TITULO.len()..];
    let fin = resto
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
        .unwrap_or(resto.len());
    let token = &resto[..fin];
    token_valido(token).then(|| token.to_string())
}

/// Ordered provider ids of one agent, oldest first: the current id is the
/// last. Duplicates collapse; an empty id is never kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Linaje {
    sesiones: Vec<String>,
}

impl Linaje {
    /// Lineage from ids in any order-bearing container.
    #[must_use]
    pub fn desde<I: IntoIterator<Item = S>, S: Into<String>>(ids: I) -> Self {
        let mut linaje = Self::default();
        for id in ids {
            linaje.anotar(&id.into());
        }
        linaje
    }

    /// The live id: the last one recorded.
    #[must_use]
    pub fn actual(&self) -> Option<&str> {
        self.sesiones.last().map(String::as_str)
    }

    /// Every id, oldest first.
    #[must_use]
    pub fn todas(&self) -> &[String] {
        &self.sesiones
    }

    /// Whether `id` is any member of the chain.
    #[must_use]
    pub fn contiene(&self, id: &str) -> bool {
        !id.is_empty() && self.sesiones.iter().any(|s| s == id)
    }

    /// Adds `id` as the successor; `true` when it was new and non-empty.
    pub fn anotar(&mut self, id: &str) -> bool {
        let id = id.trim();
        if id.is_empty() || self.contiene(id) {
            return false;
        }
        self.sesiones.push(id.to_string());
        true
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn linaje_guarda_orden_y_no_duplica() {
        let mut l = Linaje::default();
        assert!(!l.anotar(""));
        assert!(l.anotar("a"));
        assert!(!l.anotar("a"));
        assert!(l.anotar("b"));
        assert_eq!(l.todas(), ["a".to_string(), "b".to_string()]);
        assert_eq!(l.actual(), Some("b"));
        assert!(l.contiene("a"));
        assert_eq!(Linaje::desde(["x", "x", "y"]).todas(), ["x", "y"]);
    }

    #[test]
    fn token_valido_es_forma_de_palabra() {
        assert!(token_valido("ses_abc-123"));
        assert!(token_valido("550e8400-e29b-41d4-a716-446655440000"));
        assert!(!token_valido(""));
        assert!(!token_valido("  "));
        assert!(!token_valido("dos palabras"));
        assert!(!token_valido("con/slash"));
    }

    #[test]
    fn el_titulo_lleva_y_devuelve_el_token() {
        let t = titulo_con_token("PM-x", "ses_1");
        assert_eq!(t, "PM-x · agente:ses_1");
        assert_eq!(token_del_titulo(&t).as_deref(), Some("ses_1"));
        assert_eq!(titulo_con_token(&t, "ses_2"), t);
        assert_eq!(token_del_titulo("PM-x"), None);
        assert_eq!(token_del_titulo("PM-x · agente: "), None);
    }
}
