//! Closed cause list (RELANZAR-MOTIVO).
//!
//! The single source of truth for why a request is relaunched, returned or
//! discarded: every entry point (`descartar`, `lanzar --retry`,
//! `revisar … devuelve`) accepts exactly [`REVISION_CAUSES`], so a request
//! returned by review is discarded with its real cause. No free text, no
//! other list elsewhere.

/// Every accepted cause, in stable display order.
///
/// `bug-flujo` is only a real flow failure with the request already working;
/// a launch that never got a session is `sin-sesion` and one that had a
/// session but never advanced is `sin-avance` (CAUSA-DESCARTE-SEPARADA).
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

/// The accepted cause, or `None` for anything else (including empty text).
///
/// The match is exact: no trimming, no case folding, so `--causa Rojo-dev`
/// is refused with the usage instead of silently coerced.
#[must_use]
pub fn parse_revision_cause(raw: &str) -> Option<&'static str> {
    REVISION_CAUSES.iter().find(|c| **c == raw).copied()
}

/// Exact usage refusing `lanzar --retry` without a closed `--causa`.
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
        revision_choice_syntax()
    )
}

/// `{rojo-dev|…|revision-calidad}` for usages.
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
        discard_usage, launch_usage, parse_revision_cause, review_usage, revision_choice_syntax,
        REVISION_CAUSES,
    };

    #[test]
    fn the_list_has_exactly_the_owner_causes() {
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
    }

    #[test]
    fn parse_accepts_only_exact_closed_causes() {
        for cause in REVISION_CAUSES {
            assert_eq!(parse_revision_cause(cause), Some(*cause));
        }
        for raw in [
            "",
            "  ",
            "ya no",
            "Rojo-dev",
            "ROJO-DEV",
            "rojo_dev",
            "Revision-calidad",
            "REVISION-CALIDAD",
            "revision_calidad",
            "otro",
        ] {
            assert_eq!(parse_revision_cause(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn usages_name_the_closed_list() {
        let choices = revision_choice_syntax();
        assert_eq!(
            choices,
            "{rojo-dev|alcance-partido|sin-sesion|sin-avance|bug-flujo|choque-pr|premisa-falsa|revision-alcance|revision-calidad}"
        );
        // One list for every entry point: a request returned by review is
        // discarded and relaunched with its real cause.
        assert!(discard_usage().contains(&choices));
        assert!(launch_usage().contains(&choices));
        assert!(review_usage().contains(&choices));
    }
}
