//! The citation and contradiction gates. Citations: each answer is checked
//! again against the evidence the review showed (the pack, the questions
//! so far and the source attached to them, every retrieval result, the
//! source of lines a recommendation changes that nothing else showed, and
//! for the plan the earlier answers), and every ID an answer cites or a
//! retrieval call issued must resolve in the inputs. Contradictions: the
//! check the driver applies to each answer (see `contradictions`), held
//! again on the recorded review.

use std::collections::BTreeSet;

use super::super::contradictions::claim_contradictions;
use super::super::driver::{earlier_answers, EngineeringReview};
use super::super::questions::{Question, QuestionAnswer, QuestionKind};
use super::super::retrieval::RetrievalHost;
use super::super::view::RepositoryView;
use super::Expected;
use crate::RetrievalOutcome;

pub(super) fn citation_failures(
    host: &RetrievalHost<'_, '_>,
    expected: &Expected<'_>,
    review: &EngineeringReview,
) -> Vec<String> {
    let view = host.view;
    let mut failures = Vec::new();
    let mut shown = expected.pack.evidence_ids.clone();
    for record in &review.retrieval {
        if record.outcome != RetrievalOutcome::Answered {
            continue;
        }
        shown.extend(record.evidence_ids.iter().cloned());
        failures.extend(
            record
                .evidence_ids
                .iter()
                .filter(|id| !view.holds_evidence(id))
                .map(|id| {
                    format!(
                        "retrieval call {} issued {id}, which the inputs do not hold",
                        record.call_id
                    )
                }),
        );
    }
    let mut answers: Vec<(QuestionKind, &QuestionAnswer)> = Vec::new();
    for (question, attached) in expected.questions.iter().zip(&expected.attached) {
        shown.extend(question.evidence_ids.iter().cloned());
        shown.extend(attached.iter().flatten().cloned());
        let Some(answer) = review
            .questions
            .iter()
            .find(|record| record.question_id == question.question_id)
            .and_then(|record| record.answer.as_ref())
        else {
            continue;
        };
        if let Err(error) = attached {
            failures.push(format!(
                "{}: answered, but its findings' source cannot be built: {error}",
                question.question_id
            ));
        }
        let resolves = answer
            .recommendations
            .iter()
            .flat_map(|recommendation| recommendation.affected_finding_ids.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        // Each rejection showed what fit of the unread source, until none
        // was left.
        loop {
            match host.unread_source(&resolves, &shown) {
                Ok(Some(source)) if !source.evidence_ids.is_subset(&shown) => {
                    shown.extend(source.evidence_ids);
                }
                Ok(_) => break,
                Err(error) => {
                    failures.push(format!(
                        "{}: the source of the lines it changes cannot be built: {error}",
                        question.question_id
                    ));
                    break;
                }
            }
        }
        failures.extend(answer_failures(view, question, answer, &shown, &answers));
        answers.push((question.kind, answer));
    }
    failures
}

fn answer_failures(
    view: &RepositoryView<'_>,
    question: &Question,
    answer: &QuestionAnswer,
    shown: &BTreeSet<String>,
    earlier: &[(QuestionKind, &QuestionAnswer)],
) -> Vec<String> {
    let id = question.question_id.as_str();
    let mut known = shown.clone();
    if question.kind == QuestionKind::RemediationPlan && !earlier.is_empty() {
        let depended = earlier
            .iter()
            .filter(|(_, answer)| question.depends_on.contains(&answer.question_id))
            .copied()
            .collect::<Vec<_>>();
        match earlier_answers(&depended, &view.source_digest) {
            Ok(rendered) => known.extend(rendered.evidence_ids),
            Err(error) => return vec![format!("{id}: the earlier answers do not render: {error}")],
        }
    }
    let earlier = earlier
        .iter()
        .map(|(_, answer)| (*answer).clone())
        .collect::<Vec<_>>();
    let mut failures = Vec::new();
    if let Err(error) = question.check_answer(answer, &known, &earlier) {
        failures.push(format!("{id}: {error}"));
    }
    failures.extend(
        answer
            .cited_ids()
            .into_iter()
            .filter(|cited| !view.holds_evidence(cited))
            .map(|cited| format!("{id} cites {cited}, which the inputs do not hold")),
    );
    failures
}

pub(super) fn contradiction_failures(
    view: &RepositoryView<'_>,
    review: &EngineeringReview,
) -> Vec<String> {
    review
        .answered()
        .flat_map(|answer| &answer.claims)
        .flat_map(|claim| claim_contradictions(view, claim))
        .collect()
}
