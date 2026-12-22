//! The single definition of a green gate `resultado`.
//!
//! A full-suite pass records `ok`; a selection pass records
//! `ok-incremental`. Both are green verdicts, and every reader of the
//! gate book asks here instead of keeping its own list, so a new green
//! value (or a retired one) changes in exactly one place.

/// Is this gate `resultado` green (`ok` or `ok-incremental`)?
#[must_use]
pub fn es_resultado_verde(resultado: &str) -> bool {
    matches!(resultado, "ok" | "ok-incremental")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_and_ok_incremental_are_green() {
        assert!(es_resultado_verde("ok"));
        assert!(es_resultado_verde("ok-incremental"));
    }

    #[test]
    fn every_other_result_is_not_green() {
        for resultado in ["rojo", "error", "cache", "verde", "", "OK"] {
            assert!(!es_resultado_verde(resultado), "{resultado}");
        }
    }
}
