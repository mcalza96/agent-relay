//! The combined verdict of one review round (VEREDICTO-COMBINADO).
//!
//! Every lens of a head gives one vote (`ok` or `devuelve`, with its
//! confidence) or falls without one. [`combined_verdict`] turns the round
//! into the one decision the engine acts on: approve the head, return it
//! with the findings, escalate it with a class, or retry the lenses that fell
//! once. It is pure: the engine reads the facts and records the event.

use crate::evento::Confidence;

/// One finding of a reviewer verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub file: String,
    pub line: Option<u64>,
    pub evidence: String,
    /// `severity: "blocking"`, or absent (fail closed); only `minor` is not.
    pub blocking: bool,
}

impl Finding {
    /// `file:line` as notices show it.
    #[must_use]
    pub fn location(&self) -> String {
        match self.line {
            Some(n) => format!("{}:{n}", self.file),
            None => self.file.clone(),
        }
    }
}

/// What one lens did over the head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LensOutcome {
    /// The lens voted. `n_blocking` is the recorded count of blocking
    /// findings; `findings` are the ones the caller could read (maybe none).
    Voted {
        approves: bool,
        confidence: Confidence,
        n_blocking: u32,
        findings: Vec<Finding>,
    },
    /// The lens fell without a verdict `times` times over this head.
    Fell { times: u32 },
}

/// One lens of the round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LensVerdict {
    pub lens: String,
    pub outcome: LensOutcome,
}

/// Thresholds of the combined verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// Least confidence every vote needs; below it the round escalates.
    pub min_confidence: Confidence,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            min_confidence: Confidence::High,
        }
    }
}

/// Why a round goes to the supervisor instead of deciding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscalationClass {
    /// Some lens approves and another returns.
    ReviewersDisagree,
    /// Some vote is below [`Policy::min_confidence`].
    LowConfidence,
    /// A lens fell twice, or the votes fit no rule (every lens returns and
    /// none names a blocking finding).
    UnclassifiedFailure,
}

impl EscalationClass {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReviewersDisagree => "reviewers_disagree",
            Self::LowConfidence => "low_confidence",
            Self::UnclassifiedFailure => "unclassified_failure",
        }
    }
}

/// The decision of one round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Combined {
    /// Every lens approves with enough confidence.
    Approve,
    /// Every lens returns and at least one finding blocks: the findings of
    /// every lens, each with its lens.
    Return(Vec<(String, Finding)>),
    /// The supervisor decides.
    Escalate(EscalationClass),
    /// The round is not complete: these lenses fell once and run again (an
    /// empty list: no lens yet).
    Retry(Vec<String>),
}

impl Combined {
    /// The stored spelling of the decision (`approve`, `return`,
    /// `escalate:<class>`, `retry`).
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Approve => "approve".to_string(),
            Self::Return(_) => "return".to_string(),
            Self::Escalate(c) => format!("escalate:{}", c.as_str()),
            Self::Retry(_) => "retry".to_string(),
        }
    }
}

/// Combines the lenses of one round. Falls come first (twice escalates,
/// once retries the lens), then disagreement, then low confidence; only a
/// unanimous, confident round approves or returns.
#[must_use]
pub fn combined_verdict(lenses: &[LensVerdict], policy: &Policy) -> Combined {
    if lenses.is_empty() {
        return Combined::Retry(Vec::new());
    }
    let mut retry = Vec::new();
    for l in lenses {
        if let LensOutcome::Fell { times } = l.outcome {
            if times >= 2 {
                return Combined::Escalate(EscalationClass::UnclassifiedFailure);
            }
            retry.push(l.lens.clone());
        }
    }
    if !retry.is_empty() {
        return Combined::Retry(retry);
    }
    let votes: Vec<(&str, bool, Confidence, u32, &[Finding])> = lenses
        .iter()
        .filter_map(|l| match &l.outcome {
            LensOutcome::Voted {
                approves,
                confidence,
                n_blocking,
                findings,
            } => Some((
                l.lens.as_str(),
                *approves,
                *confidence,
                *n_blocking,
                findings.as_slice(),
            )),
            LensOutcome::Fell { .. } => None,
        })
        .collect();
    let approving = votes.iter().filter(|v| v.1).count();
    if approving != 0 && approving != votes.len() {
        return Combined::Escalate(EscalationClass::ReviewersDisagree);
    }
    if votes.iter().any(|v| v.2 < policy.min_confidence) {
        return Combined::Escalate(EscalationClass::LowConfidence);
    }
    if approving == votes.len() {
        return Combined::Approve;
    }
    if votes.iter().all(|v| v.3 == 0) {
        return Combined::Escalate(EscalationClass::UnclassifiedFailure);
    }
    Combined::Return(
        votes
            .iter()
            .flat_map(|v| v.4.iter().map(|f| (v.0.to_string(), f.clone())))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vote(lens: &str, approves: bool, confidence: Confidence, n_blocking: u32) -> LensVerdict {
        let findings = (0..n_blocking)
            .map(|i| Finding {
                file: format!("{lens}.rs"),
                line: Some(u64::from(i) + 1),
                evidence: "e".into(),
                blocking: true,
            })
            .collect();
        LensVerdict {
            lens: lens.into(),
            outcome: LensOutcome::Voted {
                approves,
                confidence,
                n_blocking,
                findings,
            },
        }
    }

    fn fell(lens: &str, times: u32) -> LensVerdict {
        LensVerdict {
            lens: lens.into(),
            outcome: LensOutcome::Fell { times },
        }
    }

    const P: Policy = Policy {
        min_confidence: Confidence::High,
    };

    #[test]
    fn two_confident_oks_approve() {
        let r = [
            vote("a", true, Confidence::High, 0),
            vote("b", true, Confidence::High, 0),
        ];
        assert_eq!(combined_verdict(&r, &P), Combined::Approve);
    }

    #[test]
    fn an_ok_and_a_return_escalate_as_disagreement() {
        let r = [
            vote("a", true, Confidence::High, 0),
            vote("b", false, Confidence::High, 1),
        ];
        assert_eq!(
            combined_verdict(&r, &P),
            Combined::Escalate(EscalationClass::ReviewersDisagree)
        );
    }

    #[test]
    fn a_vote_below_the_threshold_escalates_as_low_confidence() {
        let r = [
            vote("a", true, Confidence::High, 0),
            vote("b", true, Confidence::Medium, 0),
        ];
        assert_eq!(
            combined_verdict(&r, &P),
            Combined::Escalate(EscalationClass::LowConfidence)
        );
        let medium = Policy {
            min_confidence: Confidence::Medium,
        };
        assert_eq!(combined_verdict(&r, &medium), Combined::Approve);
    }

    #[test]
    fn a_medium_policy_approves_unanimous_medium_votes() {
        let medium = Policy {
            min_confidence: Confidence::Medium,
        };
        let r = [
            vote("a", true, Confidence::Medium, 0),
            vote("b", true, Confidence::Medium, 0),
        ];
        assert_eq!(combined_verdict(&r, &medium), Combined::Approve);
    }

    #[test]
    fn a_medium_policy_escalates_a_low_vote() {
        let medium = Policy {
            min_confidence: Confidence::Medium,
        };
        let r = [
            vote("a", true, Confidence::Medium, 0),
            vote("b", true, Confidence::Low, 0),
        ];
        assert_eq!(
            combined_verdict(&r, &medium),
            Combined::Escalate(EscalationClass::LowConfidence)
        );
    }

    #[test]
    fn the_default_policy_requires_high_confidence() {
        assert_eq!(Policy::default().min_confidence, Confidence::High);
        let r = [
            vote("a", true, Confidence::Medium, 0),
            vote("b", true, Confidence::Medium, 0),
        ];
        assert_eq!(
            combined_verdict(&r, &Policy::default()),
            Combined::Escalate(EscalationClass::LowConfidence)
        );
    }

    #[test]
    fn two_returns_with_a_blocking_finding_return_every_finding() {
        let r = [
            vote("a", false, Confidence::High, 1),
            vote("b", false, Confidence::High, 0),
        ];
        match combined_verdict(&r, &P) {
            Combined::Return(f) => {
                assert_eq!(f.len(), 1);
                assert_eq!(f[0].0, "a");
                assert_eq!(f[0].1.location(), "a.rs:1");
            }
            otro => panic!("{otro:?}"),
        }
    }

    #[test]
    fn returns_without_a_blocking_finding_escalate() {
        let r = [
            vote("a", false, Confidence::High, 0),
            vote("b", false, Confidence::High, 0),
        ];
        assert_eq!(
            combined_verdict(&r, &P),
            Combined::Escalate(EscalationClass::UnclassifiedFailure)
        );
    }

    #[test]
    fn one_fall_retries_that_lens_and_two_escalate() {
        let r = [vote("a", true, Confidence::High, 0), fell("b", 1)];
        assert_eq!(combined_verdict(&r, &P), Combined::Retry(vec!["b".into()]));
        let r = [vote("a", true, Confidence::High, 0), fell("b", 2)];
        assert_eq!(
            combined_verdict(&r, &P),
            Combined::Escalate(EscalationClass::UnclassifiedFailure)
        );
        assert_eq!(combined_verdict(&[], &P), Combined::Retry(Vec::new()));
    }
}
