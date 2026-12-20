//! The one merge decision (PUNTO-UNICO-MERGE): whether a PR may queue, and
//! when it may not, what it waits for. Pure: the engine gathers the facts
//! from `eventos.db` and decides here, so the drainer, `mergear` and the
//! sweep answer the same.

use crate::estado::EscalationClass;
use crate::evento::ApprovalSource;

/// The reason a missing (or insufficient) approval waits.
pub const MISSING_APPROVAL: &str = "falta aprobación";

/// The approval in force over a head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    /// The head the approval was given on.
    pub head: String,
    /// Who decided it.
    pub source: ApprovalSource,
    /// `head` is another head with the same merged tree (FIRMA-DELTA).
    pub inherited: bool,
}

/// What the merge precheck (PRECHEQUEO-UNICO) said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Precheck {
    /// Nothing refused it.
    #[default]
    Passed,
    /// It waits for the signature.
    Waits(String),
    /// It refused for another reason.
    Refuses(String),
}

/// Everything the merge decision reads, all of it from the event log.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MergeFacts {
    /// The head registered for the PR (`PrAbierta`).
    pub head: Option<String>,
    /// The `Approved` in force over `head`, or inherited from the same fusion.
    pub approval: Option<Approval>,
    /// Whether the PR touches a `[firma]` zone (an unknown diff counts).
    pub in_zone: bool,
    /// Result of the merge precheck.
    pub precheck: Precheck,
    /// The delivery gate at the head: `None` without a verdict,
    /// `Some(true)` green, `Some(false)` red.
    pub gate: Option<bool>,
}

/// What to do with a merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Queue it.
    Enqueue,
    /// Nothing is wrong yet: the missing fact will arrive (no row, no red).
    Wait(String),
    /// Refused: the request goes back with the reason.
    Return(String),
    /// Needs a human: the gate or the verdicts did not converge.
    Escalate(EscalationClass),
}

/// The one merge decision: the approval rule first (an `Approved` in force;
/// inside a `[firma]` zone one from the supervisor or the owner, until
/// FIRMA-ZONAS is decided), then the precheck and the delivery gate.
#[must_use]
pub fn merge_decision(facts: &MergeFacts) -> Decision {
    if facts.head.is_none() {
        return Decision::Return("la PR no tiene head registrado".to_string());
    }
    match &facts.approval {
        None => return Decision::Wait(MISSING_APPROVAL.to_string()),
        Some(a) => {
            let signed = matches!(a.source, ApprovalSource::Supervisor | ApprovalSource::Owner);
            if facts.in_zone && !signed {
                return Decision::Wait(MISSING_APPROVAL.to_string());
            }
        }
    }
    match &facts.precheck {
        Precheck::Passed => {}
        Precheck::Waits(m) => return Decision::Wait(m.clone()),
        Precheck::Refuses(m) => return Decision::Return(m.clone()),
    }
    match facts.gate {
        Some(false) => Decision::Escalate(EscalationClass::UnclassifiedFailure),
        _ => Decision::Enqueue,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aprobada(source: ApprovalSource) -> MergeFacts {
        MergeFacts {
            head: Some("h".to_string()),
            approval: Some(Approval {
                head: "h".to_string(),
                source,
                inherited: false,
            }),
            ..MergeFacts::default()
        }
    }

    // (a) no `Approved` at all: a wait, never a red return.
    #[test]
    fn without_an_approval_the_merge_waits() {
        let facts = MergeFacts {
            head: Some("h".to_string()),
            ..MergeFacts::default()
        };
        assert_eq!(
            merge_decision(&facts),
            Decision::Wait(MISSING_APPROVAL.to_string())
        );
    }

    // (b) outside every `[firma]` zone the PM's `ok` is enough.
    #[test]
    fn outside_a_zone_a_pm_approval_enqueues() {
        let facts = aprobada(ApprovalSource::Pm);
        assert_eq!(merge_decision(&facts), Decision::Enqueue);
    }

    // (c) inside a zone only the supervisor or the owner approve.
    #[test]
    fn inside_a_zone_a_reviewers_approval_waits() {
        let facts = MergeFacts {
            in_zone: true,
            ..aprobada(ApprovalSource::Reviewers)
        };
        assert_eq!(
            merge_decision(&facts),
            Decision::Wait(MISSING_APPROVAL.to_string())
        );
        let facts = MergeFacts {
            in_zone: true,
            ..aprobada(ApprovalSource::Supervisor)
        };
        assert_eq!(merge_decision(&facts), Decision::Enqueue);
    }

    // (d) an inherited approval is the same approval; a head without one is
    // not covered.
    #[test]
    fn an_inherited_approval_covers_and_a_missing_one_does_not() {
        let mut facts = aprobada(ApprovalSource::Supervisor);
        if let Some(a) = facts.approval.as_mut() {
            a.head = "viejo".to_string();
            a.inherited = true;
        }
        assert_eq!(merge_decision(&facts), Decision::Enqueue);
        facts.approval = None;
        assert_eq!(
            merge_decision(&facts),
            Decision::Wait(MISSING_APPROVAL.to_string())
        );
    }

    #[test]
    fn a_refused_precheck_returns_and_a_red_gate_escalates() {
        let facts = MergeFacts {
            head: Some("h".to_string()),
            approval: Some(Approval {
                head: "h".to_string(),
                source: ApprovalSource::Supervisor,
                inherited: false,
            }),
            precheck: Precheck::Refuses("conflicto".to_string()),
            ..MergeFacts::default()
        };
        assert_eq!(
            merge_decision(&facts),
            Decision::Return("conflicto".to_string())
        );
        let facts = MergeFacts {
            precheck: Precheck::Passed,
            gate: Some(false),
            ..facts
        };
        assert_eq!(
            merge_decision(&facts),
            Decision::Escalate(EscalationClass::UnclassifiedFailure)
        );
    }

    #[test]
    fn a_pr_without_a_head_returns() {
        assert_eq!(
            merge_decision(&MergeFacts::default()),
            Decision::Return("la PR no tiene head registrado".to_string())
        );
    }
}
