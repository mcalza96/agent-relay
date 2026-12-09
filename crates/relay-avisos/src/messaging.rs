//! Resolved messaging identities from an already-read config (RUST-93B2).
//!
//! The `messaging` Python package used to import `core.roles` and
//! `core.thresholds` to answer three questions: which mailbox belongs to a
//! role, which mailboxes may act on an authorization, and what the effective
//! thresholds are. It now reads them through `relay config show --json`
//! (the shape is [`relay_config::ProyectoConfig`]) and resolves the same
//! values with the helpers below.
//!
//! The directory walk-up and the subprocess stay in Python; only the pure
//! resolutions live here, so they are unit-testable without fixtures. The
//! single owner of the merge rule stays [`relay_config::roles::vigentes`];
//! the two machine constants mirror `scripts/core/thresholds.py` module
//! level on purpose (they are deliberately outside `[topes]` there too).

use relay_config::roles::{self, RolEntrada};
use std::collections::HashMap;

/// Minutes of unread mail before an unregistered gestion is flagged
/// (`LINEA_QUIETA_MIN` in `scripts/core/thresholds.py`).
pub const STALE_UNREAD_MIN: f64 = 30.0;

/// Seconds of `pmset` log kept by the macOS sleep source
/// (`reposo_cache_s` in `scripts/core/thresholds.py`).
pub const SLEEP_CACHE_S: f64 = 48.0 * 3600.0;

/// Roles with a managed main session: a declared mailbox for one of these
/// wakes up (mirrors `ROLES_CON_SESION` in `scripts/core/roles.py`).
const SESSION_ROLES: &[&str] = &["po", "tecnica"];

/// Mailbox of the `po` role: the declared one, else the historic default.
#[must_use]
pub fn po_mailbox(vigentes: &HashMap<String, RolEntrada>) -> &str {
    roles::buzon_de_rol(vigentes, "po").unwrap_or(roles::PO_POR_DEFECTO)
}

/// Mailbox of the `tecnica` role: the declared one, else the historic default.
#[must_use]
pub fn technician_mailbox(vigentes: &HashMap<String, RolEntrada>) -> &str {
    roles::buzon_de_rol(vigentes, "tecnica").unwrap_or(roles::BUZON_TECNICO_HISTORICO)
}

/// Is this a managed mailbox: the PO one or a `PM-<line>` one?
/// Mirrors `core.roles.es_pm` (the technical mailbox on its own is not PM).
#[must_use]
pub fn is_pm(mailbox: &str, po: &str) -> bool {
    mailbox == po || mailbox.starts_with("PM-")
}

/// Mailboxes of the roles holding `action`, in deterministic order.
/// Mirrors the pure filter of `core.roles.roles_con_autoriza` (the
/// repo-fallback for `autoriza:*` stays with the caller, next to `proyectos`).
#[must_use]
pub fn mailboxes_with(vigentes: &HashMap<String, RolEntrada>, action: &str) -> Vec<String> {
    let mut buzones: Vec<String> = vigentes
        .iter()
        .filter(|(_, entrada)| entrada.acciones.iter().any(|a| a == action))
        .filter_map(|(rol, _)| roles::buzon_de_rol(vigentes, rol).map(str::to_string))
        .collect();
    buzones.sort();
    buzones.dedup();
    buzones
}

/// Does this mailbox hold a managed session: PM, or the declared mailbox of
/// a session role? Mirrors `core.roles.es_buzon_gestionado` (undeclared
/// historic defaults do not create sessions).
#[must_use]
pub fn is_managed(mailbox: &str, vigentes: &HashMap<String, RolEntrada>, po: &str) -> bool {
    if mailbox.is_empty() {
        return false;
    }
    if is_pm(mailbox, po) {
        return true;
    }
    SESSION_ROLES.iter().any(|rol| {
        vigentes
            .get(*rol)
            .and_then(|entrada| entrada.buzon.as_deref())
            == Some(mailbox)
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn vigentes() -> HashMap<String, RolEntrada> {
        HashMap::from([
            (
                "po".to_string(),
                RolEntrada {
                    buzon: Some("po-x".to_string()),
                    harness: None,
                    modelo: None,
                    acciones: vec!["mergear".to_string()],
                },
            ),
            (
                "tecnica".to_string(),
                RolEntrada {
                    buzon: Some("tec-x".to_string()),
                    harness: None,
                    modelo: None,
                    acciones: vec![],
                },
            ),
            (
                "juez".to_string(),
                RolEntrada {
                    buzon: Some("JZ".to_string()),
                    harness: None,
                    modelo: None,
                    acciones: vec!["autoriza:tope".to_string()],
                },
            ),
        ])
    }

    #[test]
    fn resuelve_buzones_declarados() {
        let mapa = vigentes();
        assert_eq!(po_mailbox(&mapa), "po-x");
        assert_eq!(technician_mailbox(&mapa), "tec-x");
    }

    #[test]
    fn sin_config_rige_el_historico() {
        let mapa = HashMap::new();
        assert_eq!(po_mailbox(&mapa), roles::PO_POR_DEFECTO);
        assert_eq!(technician_mailbox(&mapa), roles::BUZON_TECNICO_HISTORICO);
    }

    #[test]
    fn pm_es_po_o_linea() {
        assert!(is_pm("po-x", "po-x"));
        assert!(is_pm("PM-costos", "po-x"));
        assert!(!is_pm("tec-x", "po-x"));
        assert!(!is_pm("JZ", "po-x"));
    }

    #[test]
    fn autoriza_lista_el_buzon_que_decide() {
        assert_eq!(
            mailboxes_with(&vigentes(), "autoriza:tope"),
            vec!["JZ".to_string()]
        );
        assert!(mailboxes_with(&vigentes(), "autoriza:otro").is_empty());
    }

    #[test]
    fn gestionado_cubre_pm_y_sesion_declarada() {
        let mapa = vigentes();
        assert!(is_managed("po-x", &mapa, "po-x"));
        assert!(is_managed("PM-costos", &mapa, "po-x"));
        assert!(is_managed("tec-x", &mapa, "po-x"));
        assert!(!is_managed("JZ", &mapa, "po-x"));
        assert!(!is_managed("", &mapa, "po-x"));
    }

    #[test]
    fn el_historico_no_abre_sesion() {
        let mapa = HashMap::new();
        assert!(!is_managed(roles::BUZON_TECNICO_HISTORICO, &mapa, "PO"));
    }

    #[test]
    fn constantes_igual_que_thresholds() {
        assert_eq!(STALE_UNREAD_MIN, 30.0);
        assert_eq!(SLEEP_CACHE_S, 48.0 * 3600.0);
    }

    #[test]
    fn foto_resuelta_en_snapshot() {
        let mapa = vigentes();
        let po = po_mailbox(&mapa).to_string();
        let foto = serde_json::json!({
            "po": po,
            "tecnica": technician_mailbox(&mapa),
            "pm": is_pm("PM-costos", &po),
            "autoriza_tope": mailboxes_with(&mapa, "autoriza:tope"),
            "gestionado_tec": is_managed("tec-x", &mapa, &po),
            "constantes": [STALE_UNREAD_MIN, SLEEP_CACHE_S],
        });
        insta::assert_snapshot!(
            serde_json::to_string_pretty(&foto).unwrap_or_default(),
            @r###"{
  "autoriza_tope": [
    "JZ"
  ],
  "constantes": [
    30.0,
    172800.0
  ],
  "gestionado_tec": true,
  "pm": true,
  "po": "po-x",
  "tecnica": "tec-x"
}"###
        );
    }
}
