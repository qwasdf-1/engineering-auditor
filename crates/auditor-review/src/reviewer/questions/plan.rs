//! The plan's own checks: each step resolves something, every earlier
//! recommendation is placed once (adopted by a step, or set aside with a
//! reason), and the defects a step fixes are earlier unreported-defect
//! claims, which a re-scan cannot verify, so such a step carries no patch.

use std::collections::{BTreeMap, BTreeSet};

use super::QuestionAnswer;
use crate::{ClaimSlot, StableId};

/// What is wrong with the plan, given the answers it depends on.
pub(super) fn plan_errors(answer: &QuestionAnswer, earlier: &[&QuestionAnswer]) -> Vec<String> {
    let mut errors = Vec::new();
    if answer.recommendations.is_empty() {
        errors.push(
            "the plan has no steps: list at least one step that resolves findings".to_string(),
        );
    }
    let defects = earlier
        .iter()
        .flat_map(|earlier| &earlier.claims)
        .filter(|claim| claim.slot == ClaimSlot::UnreportedDefect)
        .map(|claim| &claim.claim_id)
        .collect::<BTreeSet<_>>();
    for step in &answer.recommendations {
        let id = step.recommendation_id.as_str();
        if step.affected_finding_ids.is_empty() && step.resolved_defect_ids.is_empty() {
            errors.push(format!(
                "plan step {id} resolves nothing: list in resolves the finding IDs or earlier unreported_defect claim IDs it fixes, or drop the step"
            ));
        }
        let unknown = step
            .resolved_defect_ids
            .iter()
            .filter(|defect| !defects.contains(defect))
            .map(StableId::as_str)
            .collect::<Vec<_>>();
        if !unknown.is_empty() {
            errors.push(format!(
                "plan step {id} resolves {}, which is not an unreported_defect claim of an earlier answer",
                unknown.join(", ")
            ));
        }
        if !step.resolved_defect_ids.is_empty() && step.patch.is_some() {
            errors.push(format!(
                "plan step {id} fixes an unreported defect, which a re-scan cannot verify, so it carries no patch: drop the patch, or move the defect to a step of its own"
            ));
        }
    }
    errors.extend(placement_errors(answer, earlier));
    errors
}

/// Every earlier recommendation is adopted by one step or set aside once
/// with a reason, and nothing else is placed.
fn placement_errors(answer: &QuestionAnswer, earlier: &[&QuestionAnswer]) -> Vec<String> {
    let mut placed = earlier
        .iter()
        .flat_map(|earlier| &earlier.recommendations)
        .map(|recommendation| (&recommendation.recommendation_id, 0_usize))
        .collect::<BTreeMap<_, _>>();
    let mut errors = Vec::new();
    let mut place = |id: &StableId, by: String| match placed.get_mut(id) {
        Some(count) => *count += 1,
        None => errors.push(format!(
            "{by} {}, which is not a recommendation of an earlier answer",
            id.as_str()
        )),
    };
    for step in &answer.recommendations {
        for adopted in &step.adopted_recommendation_ids {
            place(
                adopted,
                format!("plan step {} adopts", step.recommendation_id.as_str()),
            );
        }
    }
    for entry in &answer.set_aside {
        place(&entry.recommendation_id, "set_aside lists".to_string());
    }
    errors.extend(
        answer
            .set_aside
            .iter()
            .filter(|entry| entry.reason.trim().is_empty())
            .map(|entry| {
                format!(
                    "set_aside gives no reason for {}",
                    entry.recommendation_id.as_str()
                )
            }),
    );
    let listed = |count: fn(usize) -> bool| {
        placed
            .iter()
            .filter(|(_, placements)| count(**placements))
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>()
    };
    let unplaced = listed(|count| count == 0);
    if !unplaced.is_empty() {
        errors.push(format!(
            "earlier recommendations {} are not placed: adopt each in a step's adopts, or list it in set_aside as deferred or dropped with a reason",
            unplaced.join(", ")
        ));
    }
    let repeated = listed(|count| count > 1);
    if !repeated.is_empty() {
        errors.push(format!(
            "earlier recommendations {} are placed more than once: adopt or set aside each exactly once",
            repeated.join(", ")
        ));
    }
    errors
}
