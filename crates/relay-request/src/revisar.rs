//! Receipt review view: what the `returned` brake reads.
//!
//! The receipt and its recorded review, whether the review binds the
//! delivered commit (`vigente`) and whether it derives a `returned`
//! brake (`deriva_returned`). Moved from `relay-engine::revisar`
//! (NR-BOARD-SIN-ENGINE) so the board does not depend on the engine.

#![forbid(unsafe_code)]

/// A receipt view: what the brakes read.
#[derive(Debug, Clone, Default)]
pub struct Recibo {
    /// Request id.
    pub id: String,
    /// The delivered commit, if the receipt has one.
    pub commit: Option<String>,
    /// The recorded review, if any.
    pub revision: Option<Revision>,
}

/// A recorded review.
#[derive(Debug, Clone, Default)]
pub struct Revision {
    /// `ok` or `devuelve`.
    pub veredicto: String,
    /// The commit the review binds to.
    pub commit: Option<String>,
    /// Why it was returned.
    pub motivo: String,
}

/// Whether the review binds the delivered commit (`vigente`).
#[must_use]
pub fn vigente(recibo: &Recibo) -> bool {
    recibo
        .revision
        .as_ref()
        .is_some_and(|r| recibo.commit.is_some() && r.commit == recibo.commit)
}

/// Whether the receipt derives a `returned` brake (`deriva_returned`).
#[must_use]
pub fn deriva_returned(recibo: &Recibo) -> bool {
    recibo
        .revision
        .as_ref()
        .is_some_and(|r| r.veredicto == "devuelve" && vigente(recibo))
}
