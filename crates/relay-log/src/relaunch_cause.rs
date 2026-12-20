//! Closed relaunch cause list (RELANZAR-MOTIVO).
//!
//! The single source of truth for why a request is relaunched or discarded:
//! `descartar` only accepts [`RELAUNCH_CAUSES`]; `lanzar --retry` accepts the
//! wider [`REVISION_CAUSES`] so rework after a `devuelve` keeps its real
//! cause. The per-day reader in [`crate::consultas`] counts exactly the
//! relaunch list. No free text, no other list elsewhere.

/// Every accepted relaunch cause, in stable display order.
///
/// `bug-flujo` is only a real flow failure with the request already working;
/// a launch that never got a session is `sin-sesion` and one that had a
/// session but never advanced is `sin-avance` (CAUSA-DESCARTE-SEPARADA).
pub const RELAUNCH_CAUSES: &[&str] = &[
    "rojo-dev",
    "alcance-partido",
    "sin-sesion",
    "sin-avance",
    "bug-flujo",
    "choque-pr",
    "premisa-falsa",
];

/// Every accepted review-return cause (METRICAS-POR-PR): the relaunch list
/// plus the two review-specific ones. `revisar … devuelve` only accepts
/// these; the cause lands in the receipt revision and the typed event.
pub const REVISION_CAUSES: &[&str] = &[
    "rojo-dev",
    "alcance-partido",
    "sin-sesion",
    "sin-avance",
    "bug-flujo",
    "choque-pr",
    "premisa-falsa",
    "revision-alcance",
    "revision-calidad",
];

fn parse_en(lista: &[&'static str], raw: &str) -> Option<&'static str> {
    lista.iter().find(|c| **c == raw).copied()
}

/// The accepted cause, or `None` for anything else (including empty text).
///
/// The match is exact: no trimming, no case folding, so `--causa Rojo-dev`
/// is refused with the usage instead of silently coerced.
#[must_use]
pub fn parse_relaunch_cause(raw: &str) -> Option<&'static str> {
    parse_en(RELAUNCH_CAUSES, raw)
}

/// The accepted review-return cause, or `None` for anything else
/// (including empty text). Exact match, like [`parse_relaunch_cause`].
#[must_use]
pub fn parse_revision_cause(raw: &str) -> Option<&'static str> {
    parse_en(REVISION_CAUSES, raw)
}

/// `{rojo-dev|alcance-partido|sin-sesion|sin-avance|bug-flujo|choque-pr|premisa-falsa}`
/// for usages.
#[must_use]
pub fn choice_syntax() -> String {
    format!("{{{}}}", RELAUNCH_CAUSES.join("|"))
}

/// Exact usage refusing `lanzar --retry` without a closed `--causa`.
/// The retry accepts the review list ([`REVISION_CAUSES`]): rework after a
/// `devuelve` relaunches with its real cause (RETRY-CAUSA-REVISION).
#[must_use]
pub fn launch_usage() -> String {
    format!(
        "usage: relay inbox lanzar ROOT --ticket T --prompt P [--pm PM (obsoleto)] \
         [--from X] [--repo R] [--harness H] [--modelo M] [--retry [SHA] --causa {}]",
        revision_choice_syntax()
    )
}

/// Exact usage refusing `descartar` without a closed `--causa`.
#[must_use]
pub fn discard_usage() -> String {
    format!(
        "usage: relay dev_worktree descartar <root> --pedido ID --causa {}",
        choice_syntax()
    )
}

/// `{…|revision-alcance|revision-calidad}` for usages.
#[must_use]
pub fn revision_choice_syntax() -> String {
    format!("{{{}}}", REVISION_CAUSES.join("|"))
}

/// Exact usage refusing `revisar … devuelve` without a closed `--causa`.
#[must_use]
pub fn review_usage() -> String {
    format!(
        "usage: relay dev_worktree revisar <id> devuelve --causa {}",
        revision_choice_syntax()
    )
}

#[cfg(test)]
mod tests {
    use super::{
        choice_syntax, discard_usage, launch_usage, parse_relaunch_cause, parse_revision_cause,
        review_usage, revision_choice_syntax, RELAUNCH_CAUSES, REVISION_CAUSES,
    };

    #[test]
    fn the_list_has_exactly_the_owner_causes() {
        assert_eq!(
            RELAUNCH_CAUSES,
            &[
                "rojo-dev",
                "alcance-partido",
                "sin-sesion",
                "sin-avance",
                "bug-flujo",
                "choque-pr",
                "premisa-falsa"
            ]
        );
    }

    #[test]
    fn parse_accepts_only_exact_closed_causes() {
        for cause in RELAUNCH_CAUSES {
            assert_eq!(parse_relaunch_cause(cause), Some(*cause));
        }
        for raw in [
            "", "  ", "ya no", "Rojo-dev", "ROJO-DEV", "rojo_dev", "otro",
        ] {
            assert_eq!(parse_relaunch_cause(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn usages_name_the_closed_list() {
        let choices = choice_syntax();
        assert_eq!(
            choices,
            "{rojo-dev|alcance-partido|sin-sesion|sin-avance|bug-flujo|choque-pr|premisa-falsa}"
        );
        assert!(discard_usage().contains(&choices));
        // The retry accepts the review list, so a rework after a `devuelve`
        // relaunches with its real cause (RETRY-CAUSA-REVISION).
        let revision = revision_choice_syntax();
        assert!(revision.contains("revision-alcance") && revision.contains("revision-calidad"));
        assert!(launch_usage().contains(&revision));
    }

    #[test]
    fn the_revision_list_extends_the_relaunch_one() {
        assert_eq!(
            REVISION_CAUSES,
            &[
                "rojo-dev",
                "alcance-partido",
                "sin-sesion",
                "sin-avance",
                "bug-flujo",
                "choque-pr",
                "premisa-falsa",
                "revision-alcance",
                "revision-calidad"
            ]
        );
        for cause in RELAUNCH_CAUSES {
            assert!(REVISION_CAUSES.contains(cause), "{cause}");
        }
    }

    #[test]
    fn revision_parse_accepts_only_its_closed_causes() {
        for cause in REVISION_CAUSES {
            assert_eq!(parse_revision_cause(cause), Some(*cause));
        }
        for raw in [
            "",
            "  ",
            "ya no",
            "Revision-calidad",
            "REVISION-CALIDAD",
            "revision_calidad",
            "otro",
        ] {
            assert_eq!(parse_revision_cause(raw), None, "{raw:?}");
        }
        // The relaunch list stays narrower: the review-only causes refuse it.
        assert_eq!(parse_relaunch_cause("revision-calidad"), None);
        let choices = revision_choice_syntax();
        assert!(choices.contains("revision-alcance") && choices.contains("revision-calidad"));
        assert!(review_usage().contains(&choices));
    }
}
