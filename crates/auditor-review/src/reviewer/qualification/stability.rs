//! Agreement between runs on one input. Two runs ask the same questions
//! the inputs decide, and closing questions built from their own answers
//! (the plan's ID covers whether a defect search was asked), so questions
//! are matched by kind and place among their kind. For each pair of runs,
//! every hotspot question's verdicts must agree (the same or adjacent on
//! the scale) on at least the policy's share of the subjects both judged,
//! and the two plans' steps must have counterparts in that share: a step
//! agrees when the other plan has a step resolving at least one of the
//! same findings (step IDs are content-derived, and the same work cites
//! scope IDs of different forms), whatever the order and however the work
//! is split into steps. Defects are held to their own correctness bar, not
//! compared: the defect search, and steps that only fix defects, are left
//! out. A question both asked and one answered is a disagreement too.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::super::driver::{EngineeringReview, QuestionRecord};
use super::super::questions::{QuestionAnswer, QuestionKind};
use super::LISTED_FAILURES;
use crate::ContextualRecommendation;

/// How much two runs must agree. Provisional until Phase B measures real
/// runs.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StabilityPolicy {
    /// The share of compared items two runs must agree on.
    pub min_overlap: f64,
}

impl Default for StabilityPolicy {
    fn default() -> Self {
        Self { min_overlap: 0.5 }
    }
}

/// What one comparison found the two runs agree on: hotspot subjects
/// with agreeing verdicts, or plan steps with a counterpart.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Agreement {
    /// The first run's question.
    pub question_id: String,
    pub shared: usize,
    pub compared: usize,
}

impl Agreement {
    fn holds(&self, policy: StabilityPolicy) -> bool {
        self.shared as f64 >= policy.min_overlap * self.compared as f64
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PairStability {
    /// Indexes of the two runs.
    pub runs: [usize; 2],
    /// Per hotspot question: subjects whose verdicts agree, over subjects
    /// both runs judged.
    pub hotspots: Vec<Agreement>,
    /// Steps of both plans that the other plan has a counterpart for,
    /// over all steps of both plans.
    pub plan: Option<Agreement>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StabilityResult {
    pub policy: StabilityPolicy,
    pub pairs: Vec<PairStability>,
    pub passed: bool,
    pub failures: Vec<String>,
}

pub(super) fn compare(reviews: &[&EngineeringReview], policy: StabilityPolicy) -> StabilityResult {
    let mut pairs = Vec::new();
    let mut failures = Vec::new();
    if reviews.len() < 2 {
        failures.push("stability needs two runs on one input".to_string());
    }
    for first in 0..reviews.len() {
        for second in first + 1..reviews.len() {
            let pair = compare_pair([first, second], reviews[first], reviews[second]);
            failures.extend(pair_failures(&pair, reviews, policy));
            pairs.push(pair);
        }
    }
    failures.truncate(LISTED_FAILURES);
    StabilityResult {
        policy,
        passed: failures.is_empty(),
        pairs,
        failures,
    }
}

fn compare_pair(
    runs: [usize; 2],
    first: &EngineeringReview,
    second: &EngineeringReview,
) -> PairStability {
    let mut hotspots = Vec::new();
    let mut plan = None;
    for (kind, left, right) in answered_in_both(first, second) {
        let question_id = left.question_id.as_str().to_string();
        match kind {
            QuestionKind::HotspotAssessment => {
                let judged = left
                    .verdicts
                    .iter()
                    .filter_map(|verdict| {
                        let other = right
                            .verdicts
                            .iter()
                            .find(|other| other.subject == verdict.subject)?;
                        Some(verdict.verdict.agrees_with(other.verdict))
                    })
                    .collect::<Vec<_>>();
                hotspots.push(Agreement {
                    question_id,
                    shared: judged.iter().filter(|agrees| **agrees).count(),
                    compared: judged.len(),
                });
            }
            QuestionKind::RemediationPlan => {
                plan = Some(Agreement {
                    question_id,
                    shared: with_counterpart(left, right) + with_counterpart(right, left),
                    compared: finding_steps(left).count() + finding_steps(right).count(),
                });
            }
            QuestionKind::SharedRootCause
            | QuestionKind::ArchitectureReview
            | QuestionKind::UnreportedDefects => {}
        }
    }
    PairStability {
        runs,
        hotspots,
        plan,
    }
}

fn pair_failures(
    pair: &PairStability,
    reviews: &[&EngineeringReview],
    policy: StabilityPolicy,
) -> Vec<String> {
    let [first, second] = pair.runs;
    let label = format!("runs {first} and {second}");
    let mut failures = one_sided(reviews[first], reviews[second])
        .into_iter()
        .map(|question| format!("{label}: only one answered {question}"))
        .collect::<Vec<_>>();
    if pair.hotspots.is_empty() && pair.plan.is_none() {
        failures.push(format!("{label}: no hotspot or plan answer to compare"));
    }
    failures.extend(
        pair.hotspots
            .iter()
            .chain(&pair.plan)
            .filter(|overlap| !overlap.holds(policy))
            .map(|overlap| {
                format!(
                    "{label}: {} shares {} of {}",
                    overlap.question_id, overlap.shared, overlap.compared
                )
            }),
    );
    failures
}

/// The questions both runs asked, matched by kind and place among their
/// kind.
fn asked_in_both<'r>(
    first: &'r EngineeringReview,
    second: &'r EngineeringReview,
) -> Vec<(&'r QuestionRecord, &'r QuestionRecord)> {
    let placed = |review: &'r EngineeringReview| {
        let mut seen = BTreeMap::<QuestionKind, usize>::new();
        review
            .questions
            .iter()
            .map(|record| {
                let place = seen.entry(record.kind).or_default();
                *place += 1;
                ((record.kind, *place), record)
            })
            .collect::<BTreeMap<_, _>>()
    };
    let second = placed(second);
    placed(first)
        .into_iter()
        .filter_map(|(place, left)| Some((left, *second.get(&place)?)))
        .collect()
}

fn answered_in_both<'r>(
    first: &'r EngineeringReview,
    second: &'r EngineeringReview,
) -> Vec<(QuestionKind, &'r QuestionAnswer, &'r QuestionAnswer)> {
    asked_in_both(first, second)
        .into_iter()
        .filter_map(|(left, right)| {
            Some((left.kind, left.answer.as_ref()?, right.answer.as_ref()?))
        })
        .collect()
}

/// Questions both runs asked and exactly one answered.
fn one_sided(first: &EngineeringReview, second: &EngineeringReview) -> Vec<String> {
    asked_in_both(first, second)
        .into_iter()
        .filter(|(left, right)| left.answer.is_some() != right.answer.is_some())
        .map(|(left, _)| left.question_id.as_str().to_string())
        .collect()
}

/// The plan's steps that resolve findings.
fn finding_steps(plan: &QuestionAnswer) -> impl Iterator<Item = &ContextualRecommendation> {
    plan.recommendations
        .iter()
        .filter(|step| !step.affected_finding_ids.is_empty())
}

/// How many of `plan`'s steps resolve a finding some step of `other`
/// resolves.
fn with_counterpart(plan: &QuestionAnswer, other: &QuestionAnswer) -> usize {
    let resolved = finding_steps(other)
        .flat_map(|step| &step.affected_finding_ids)
        .collect::<BTreeSet<_>>();
    finding_steps(plan)
        .filter(|step| {
            step.affected_finding_ids
                .iter()
                .any(|id| resolved.contains(id))
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overlap_holds_at_the_policy_share() {
        let policy = StabilityPolicy::default();
        let overlap = |shared, compared| Agreement {
            question_id: String::new(),
            shared,
            compared,
        };
        assert!(overlap(2, 3).holds(policy));
        assert!(!overlap(1, 3).holds(policy));
        assert!(overlap(0, 0).holds(policy));
    }
}
