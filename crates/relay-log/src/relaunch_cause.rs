//! Closed relaunch cause list (RELANZAR-MOTIVO).
//!
//! The single source of truth for why a request is relaunched or discarded:
//! `lanzar --retry` and `descartar` only accept these values, and the per-day
//! reader in [`crate::consultas`] counts exactly them. No free text, no other
//! list elsewhere: every CLI validates through [`parse_relaunch_cause`].

/// Every accepted relaunch cause, in stable display order.
pub const RELAUNCH_CAUSES: &[&str] = &[
    "rojo-dev",
    "alcance-partido",
    "bug-flujo",
    "choque-pr",
    "premisa-falsa",
];

/// The accepted cause, or `None` for anything else (including empty text).
///
/// The match is exact: no trimming, no case folding, so `--causa Rojo-dev`
/// is refused with the usage instead of silently coerced.
#[must_use]
pub fn parse_relaunch_cause(raw: &str) -> Option<&'static str> {
    RELAUNCH_CAUSES.iter().find(|c| **c == raw).copied()
}

/// `{rojo-dev|alcance-partido|bug-flujo|choque-pr|premisa-falsa}` for usages.
#[must_use]
pub fn choice_syntax() -> String {
    format!("{{{}}}", RELAUNCH_CAUSES.join("|"))
}

/// Exact usage refusing `lanzar --retry` without a closed `--causa`.
#[must_use]
pub fn launch_usage() -> String {
    format!(
        "usage: relay inbox lanzar ROOT --pm PM --ticket T --prompt P \
         [--from X] [--repo R] [--linea L] [--harness H] [--retry [SHA] --causa {}]",
        choice_syntax()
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

#[cfg(test)]
mod tests {
    use super::{
        choice_syntax, discard_usage, launch_usage, parse_relaunch_cause, RELAUNCH_CAUSES,
    };

    #[test]
    fn the_list_has_exactly_the_five_owner_causes() {
        assert_eq!(
            RELAUNCH_CAUSES,
            &[
                "rojo-dev",
                "alcance-partido",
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
            "{rojo-dev|alcance-partido|bug-flujo|choque-pr|premisa-falsa}"
        );
        assert!(launch_usage().contains(&choices));
        assert!(discard_usage().contains(&choices));
    }
}
