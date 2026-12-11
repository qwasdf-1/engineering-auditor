//! The `answer_question` tool: the reviewer sends one whole answer, naming
//! its claims and recommendations with refs of its own choosing; the host
//! turns refs into content-derived IDs and holds the answer to the
//! question with [`Question::check_answer`]. A rejected answer is held,
//! and a revision sends only the items it replaces, adds, or removes
//! ([`super::revision`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;

use super::super::cited_source::unread_findings;
use super::super::contradictions::claim_contradictions;
use super::super::document::{BoundedDocument, Item, Row, Section};
use super::super::questions::QuestionKind;
use super::super::view::RepositoryView;
use super::adopt::{recommendation_draft, RecommendationArgument};
use super::import_facts::{wrong_import_facts, ImportFact};
use crate::{
    ClaimConfidence, ClaimDraft, ClaimSlot, ClaimStatus, ContextualRecommendation,
    EngineeringClaim, EngineeringClaimKind, Question, QuestionAnswer, SetAside, StableId,
    SubjectVerdict,
};

/// Bytes the earlier answers shown to the plan may take.
const EARLIER_ANSWERS_BYTES: usize = 24 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerArguments {
    #[serde(default)]
    claims: Vec<ClaimArgument>,
    #[serde(default)]
    recommendations: Vec<RecommendationArgument>,
    #[serde(default)]
    ranking: Vec<String>,
    #[serde(default)]
    verdicts: Vec<SubjectVerdict>,
    #[serde(default)]
    set_aside: Vec<SetAside>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimArgument {
    #[serde(rename = "ref")]
    reference: String,
    slot: ClaimSlot,
    kind: EngineeringClaimKind,
    proposition: String,
    status: ClaimStatus,
    supporting_evidence_ids: Vec<String>,
    #[serde(default)]
    counter_evidence_ids: Vec<String>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    assumptions: Vec<String>,
    confidence: ClaimConfidence,
    #[serde(default)]
    imports: Vec<ImportFact>,
    failure_scenario: Option<String>,
    reproduction: Option<String>,
}

/// An accepted answer and the IDs its refs became.
pub(super) struct Accepted {
    pub(super) answer: QuestionAnswer,
    pub(super) claim_ids: Vec<(String, StableId)>,
    pub(super) recommendation_ids: Vec<(String, StableId)>,
}

/// Builds the answer from the tool's arguments and checks it; the error
/// lists everything to fix.
pub(super) fn accept(
    question: &Question,
    arguments: &Value,
    view: &RepositoryView<'_>,
    known_evidence_ids: &BTreeSet<String>,
    earlier: &[QuestionAnswer],
) -> Result<Accepted, String> {
    let arguments: AnswerArguments = serde_json::from_value(arguments.clone())
        .map_err(|error| format!("invalid arguments: {}", locate(arguments, error)))?;
    let built_claims = claims(question, &arguments.claims)?;
    let claim_ids = built_claims
        .iter()
        .map(|(reference, claim)| (reference.clone(), claim.claim_id.clone()))
        .collect::<Vec<_>>();
    let depended = earlier
        .iter()
        .filter(|answer| question.depends_on.contains(&answer.question_id))
        .collect::<Vec<_>>();
    let earlier_claims = depended
        .iter()
        .flat_map(|answer| answer.claims.iter().map(|claim| claim.claim_id.clone()))
        .collect::<BTreeSet<_>>();
    let adoptable = depended
        .iter()
        .flat_map(|answer| &answer.recommendations)
        .collect::<Vec<_>>();
    let adoptable =
        (question.kind == QuestionKind::RemediationPlan).then_some(adoptable.as_slice());
    let mut recommendation_ids = Vec::new();
    let mut recommendations = Vec::new();
    let mut seen = BTreeSet::new();
    for argument in arguments.recommendations {
        if argument.reference.trim().is_empty() || !seen.insert(argument.reference.clone()) {
            return Err(format!(
                "recommendation ref `{}` is empty or used twice",
                argument.reference
            ));
        }
        let premise_claim_ids = argument
            .premises
            .iter()
            .map(|premise| {
                claim_ids
                    .iter()
                    .find(|(reference, _)| reference == premise)
                    .map(|(_, id)| id.clone())
                    .or_else(|| {
                        earlier_claims
                            .iter()
                            .find(|id| id.as_str() == premise)
                            .cloned()
                    })
                    .ok_or_else(|| {
                        format!(
                            "recommendation `{}` premise `{premise}` is neither a claim ref of this answer nor a claim ID of an earlier answer",
                            argument.reference
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let reference = argument.reference.clone();
        let recommendation = recommendation_draft(argument, premise_claim_ids, adoptable)
            .and_then(|draft| {
                ContextualRecommendation::from_draft(question.question_id.clone(), draft)
            })
            .map_err(|error| format!("recommendation `{reference}`: {error}"))?;
        recommendation_ids.push((reference, recommendation.recommendation_id.clone()));
        recommendations.push(recommendation);
    }
    let ranking = arguments
        .ranking
        .into_iter()
        .map(|entry| {
            recommendation_ids
                .iter()
                .find(|(reference, _)| *reference == entry)
                .map_or(entry, |(_, id)| id.as_str().to_string())
        })
        .collect();
    let answer = QuestionAnswer {
        question_id: question.question_id.clone(),
        claims: built_claims.into_iter().map(|(_, claim)| claim).collect(),
        recommendations,
        ranking,
        verdicts: arguments.verdicts,
        set_aside: arguments.set_aside,
    };
    question
        .check_answer(&answer, known_evidence_ids, earlier)
        .and_then(|()| unread_changes(&answer, view, known_evidence_ids))
        .and_then(|()| {
            let contradictions = answer
                .claims
                .iter()
                .flat_map(|claim| claim_contradictions(view, claim))
                .collect::<Vec<_>>();
            if contradictions.is_empty() {
                Ok(())
            } else {
                Err(format!("{}{CONTRADICTION}", contradictions.join("; ")))
            }
        })
        .and_then(|()| {
            let wrong = wrong_import_facts(
                arguments
                    .claims
                    .iter()
                    .map(|claim| (claim.reference.as_str(), claim.imports.as_slice())),
                view,
            );
            if wrong.is_empty() {
                Ok(())
            } else {
                Err(wrong.join("; "))
            }
        })
        .map_err(|error| with_refs(error, &claim_ids, &recommendation_ids))?;
    Ok(Accepted {
        answer,
        claim_ids,
        recommendation_ids,
    })
}

/// A recommendation changes the code of the findings it resolves, so each
/// such finding's line must lie in a source span the review has shown: a
/// read, or a span a question carried. Findings with no line (a file's
/// size, a module's shape) need no read.
fn unread_changes(
    answer: &QuestionAnswer,
    view: &RepositoryView<'_>,
    known_evidence_ids: &BTreeSet<String>,
) -> Result<(), String> {
    let errors = answer
        .recommendations
        .iter()
        .filter_map(|recommendation| {
            let unread = unread_findings(
                &recommendation.affected_finding_ids,
                view,
                known_evidence_ids,
            )
            .into_iter()
            .map(|finding| {
                let path = finding.path.as_deref().unwrap_or_default();
                let line = finding.line.unwrap_or_default();
                format!("{} at {path}:{line}", finding.evidence_id())
            })
            .collect::<Vec<_>>();
            (!unread.is_empty()).then(|| {
                format!(
                    "recommendation {} resolves findings whose lines no read has shown: {}",
                    recommendation.recommendation_id.as_str(),
                    unread.join(", ")
                )
            })
        })
        .collect::<Vec<_>>();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("{}{UNREAD_CHANGE}", errors.join("; ")))
    }
}

/// For a recommendation that changes lines it has not read.
const UNREAD_CHANGE: &str = "; a change rests on the code it changes: the source of those lines follows where it fits, so revise the recommendation with it, read any lines named instead with read_source, or drop the finding from resolves";

/// A field error inside a held claim or recommendation, prefixed with the
/// item it is in.
fn locate(arguments: &Value, error: serde_json::Error) -> String {
    let failing = |list: &str, noun: &str| {
        arguments[list].as_array()?.iter().find_map(|item| {
            let error = match list {
                "claims" => serde_json::from_value::<ClaimArgument>(item.clone()).err(),
                _ => serde_json::from_value::<RecommendationArgument>(item.clone()).err(),
            }?;
            let reference = item["ref"].as_str().unwrap_or("?");
            Some(format!("{noun} `{reference}`: {error}"))
        })
    };
    failing("claims", "claim")
        .or_else(|| failing("recommendations", "recommendation"))
        .or_else(|| failing_set_aside(arguments))
        .unwrap_or_else(|| error.to_string())
}

/// The first `set_aside` item that does not parse, naming its index and
/// the value it gave.
fn failing_set_aside(arguments: &Value) -> Option<String> {
    arguments["set_aside"]
        .as_array()?
        .iter()
        .enumerate()
        .find_map(|(index, item)| {
            let error = serde_json::from_value::<SetAside>(item.clone()).err()?;
            let id = &item["recommendation_id"];
            Some(match id.as_str().map(StableId::parse) {
                Some(Err(_)) => format!(
                    "set_aside item {index}: recommendation_id {id} is not an earlier recommendation's ID; copy one whole as shown (contextual-recommendation:3), and leave out an item with none"
                ),
                _ => format!("set_aside item {index}: {error}"),
            })
        })
}

/// The claims by ref, in the order the refs were given. A claim's ID covers
/// the IDs of the claims it depends on, so dependencies are built first.
fn claims(
    question: &Question,
    arguments: &[ClaimArgument],
) -> Result<Vec<(String, EngineeringClaim)>, String> {
    let refs = arguments
        .iter()
        .map(|claim| claim.reference.as_str())
        .collect::<Vec<_>>();
    if refs.iter().any(|reference| reference.trim().is_empty())
        || refs.iter().collect::<BTreeSet<_>>().len() != refs.len()
    {
        return Err("every claim needs a ref of its own".to_string());
    }
    for claim in arguments {
        if let Some(missing) = claim
            .depends_on
            .iter()
            .find(|dependency| !refs.contains(&dependency.as_str()))
        {
            return Err(format!(
                "claim `{}` depends on `{missing}`, which is not a claim ref of this answer",
                claim.reference
            ));
        }
    }
    let mut ids = BTreeMap::<&str, StableId>::new();
    let mut built = BTreeMap::<&str, EngineeringClaim>::new();
    while built.len() < arguments.len() {
        let ready = arguments.iter().find(|claim| {
            !built.contains_key(claim.reference.as_str())
                && claim
                    .depends_on
                    .iter()
                    .all(|dependency| ids.contains_key(dependency.as_str()))
        });
        let Some(claim) = ready else {
            return Err("the claims' depends_on refs form a cycle".to_string());
        };
        let record = EngineeringClaim::from_draft(question.question_id.clone(), draft(claim, &ids))
            .map_err(|error| format!("claim `{}`: {error}", claim.reference))?;
        ids.insert(&claim.reference, record.claim_id.clone());
        built.insert(&claim.reference, record);
    }
    Ok(refs
        .into_iter()
        .map(|reference| {
            let claim = built.remove(reference).expect("every ref was built");
            (reference.to_string(), claim)
        })
        .collect())
}

fn draft(claim: &ClaimArgument, ids: &BTreeMap<&str, StableId>) -> ClaimDraft {
    ClaimDraft {
        slot: claim.slot,
        kind: claim.kind,
        proposition: claim.proposition.clone(),
        status: claim.status,
        supporting_evidence_ids: claim.supporting_evidence_ids.clone(),
        counter_evidence_ids: claim.counter_evidence_ids.clone(),
        dependency_claim_ids: claim
            .depends_on
            .iter()
            .map(|dependency| ids[dependency.as_str()].clone())
            .collect(),
        assumptions: claim.assumptions.clone(),
        confidence: claim.confidence,
        failure_scenario: claim.failure_scenario.clone(),
        reproduction: claim.reproduction.clone(),
    }
}

/// The checker's reasons name host IDs; name the reviewer's refs instead.
pub(super) fn with_refs(
    error: String,
    claim_ids: &[(String, StableId)],
    recommendation_ids: &[(String, StableId)],
) -> String {
    let mut error = claim_ids
        .iter()
        .chain(recommendation_ids)
        .fold(error, |error, (reference, id)| {
            error.replace(id.as_str(), &format!("`{reference}`"))
        });
    // Unknown evidence is listed quoted; a claim's own ID is not.
    if error.contains("cites unknown evidence") {
        for (prefix, hint) in UNKNOWN_EVIDENCE_HINTS {
            if error.contains(prefix) {
                error.push_str(hint);
            }
        }
        error.push_str(UNKNOWN_EVIDENCE);
    }
    error
}

/// For a claim that contradicts its own citations: how to revise it.
const CONTRADICTION: &str = "; cite each ID once, as support or as counter evidence, and give a cited finding's measured values as its evidence states them";

/// For any unknown cited ID: what counts as evidence.
const UNKNOWN_EVIDENCE: &str = "; cite only IDs shown to you in brackets, copied whole (finding:12, not EA-... or 12); a tool name, a tool call, or a path is not evidence, and a finding the scan does not report has no ID: say so in the proposition or assumptions instead";

/// What to do about an unknown cited ID of each kind.
const UNKNOWN_EVIDENCE_HINTS: [(&str, &str); 2] = [
    (
        "\"engineering-claim:",
        "; a claim ID from an earlier answer is a premise for a recommendation, not evidence for a claim: cite the evidence that claim cites",
    ),
    (
        "\"source-span:",
        "; a source-span ID must lie within the lines one read returned: cite the ID the read issued or a range inside it, or read those lines first",
    ),
];

/// The tool result for an accepted answer.
pub(super) fn accepted_markdown(accepted: &Accepted) -> String {
    let mut markdown = String::from("# Answer accepted\n\n");
    for (reference, id) in accepted
        .claim_ids
        .iter()
        .chain(&accepted.recommendation_ids)
    {
        markdown.push_str(&format!("- `{reference}`: {}\n", id.as_str()));
    }
    markdown
}

/// The answers the plan builds on: each claim with its ID, so a plan step
/// can take it as a premise or fix the defect it reports, each
/// recommendation with its ID and the findings it resolves, so a step can
/// adopt it, and each hotspot verdict. Rows cite the evidence the answers
/// cited. The plan must place every recommendation, so recommendations are
/// never cut to fit; verdicts are, and claims down to none.
pub(in crate::reviewer) fn earlier_answers(
    answers: &[(QuestionKind, &QuestionAnswer)],
    source_digest: &str,
) -> Result<super::super::document::Rendered, String> {
    let sections = answers
        .iter()
        .map(|(kind, answer)| {
            let claims = answer.claims.iter().map(|claim| {
                let scenario = claim
                    .failure_scenario
                    .as_ref()
                    .map(|scenario| format!(" Fails when: {scenario}"))
                    .unwrap_or_default();
                Row::new(
                    format!(
                        "claim {} ({}, {}): {}{scenario}",
                        claim.claim_id.as_str(),
                        wire_name(&claim.slot),
                        wire_name(&claim.status),
                        claim.proposition
                    ),
                    claim.supporting_evidence_ids.clone(),
                )
            });
            let recommendations = answer.recommendations.iter().map(|step| {
                Row::new(
                    format!(
                        "recommendation {} ({}): {}",
                        step.recommendation_id.as_str(),
                        wire_name(&step.family),
                        step.summary
                    ),
                    step.affected_finding_ids.clone(),
                )
            });
            let mut items = vec![
                Item::optional_rows("Claims", claims),
                Item::whole_rows("Recommendations", recommendations),
            ];
            if !answer.verdicts.is_empty() {
                items.push(Item::rows(
                    "Verdicts",
                    answer.verdicts.iter().map(|verdict| {
                        Row::new(
                            format!("{} risk", verdict.verdict.name()),
                            vec![verdict.subject.clone()],
                        )
                    }),
                    usize::MAX,
                ));
            }
            Section::new(format!("{kind:?} {}", answer.question_id.as_str()), items)
        })
        .collect();
    BoundedDocument::new("Earlier answers", sections).render(EARLIER_ANSWERS_BYTES, source_digest)
}

/// A serde enum's wire name.
pub(in crate::reviewer) fn wire_name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_aside_item_without_an_id_is_named_with_its_value() {
        let arguments = serde_json::json!({"set_aside": [
            {"recommendation_id": "none", "disposition": "dropped", "reason": "Not worth it."}
        ]});
        let Err(error) = serde_json::from_value::<AnswerArguments>(arguments.clone()) else {
            panic!("\"none\" parsed as a recommendation ID");
        };
        let located = locate(&arguments, error);
        assert!(
            located.starts_with("set_aside item 0: recommendation_id \"none\" is not"),
            "{located}"
        );
    }
}
