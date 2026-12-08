//! The `answer_question` tool's parameters for one question: its claim
//! slots and recommendation families as the only choices, and the fields
//! its kind answers with (a hotspot's verdicts, a defect's failure
//! scenario, the plan's adoptions, set-asides, and ranking).

use serde_json::{json, Value};

use super::super::questions::QuestionKind;
use crate::{
    BenefitEvidenceMode, ClaimConfidence, ClaimSlot, ClaimStatus, DetectorAdviceRelationship,
    EngineeringClaimKind, HotspotVerdict, Materiality, Question, ToolSpec,
};

pub(super) const ANSWER_TOOL: &str = "answer_question";

const CLAIM_KINDS: [EngineeringClaimKind; 4] = [
    EngineeringClaimKind::RootCause,
    EngineeringClaimKind::Actionability,
    EngineeringClaimKind::RecommendationPremise,
    EngineeringClaimKind::ExpectedBenefit,
];
const CLAIM_STATUSES: [ClaimStatus; 5] = [
    ClaimStatus::Substantiated,
    ClaimStatus::PartiallySubstantiated,
    ClaimStatus::NotSubstantiated,
    ClaimStatus::Blocked,
    ClaimStatus::Contested,
];
const CONFIDENCES: [ClaimConfidence; 3] = [
    ClaimConfidence::Low,
    ClaimConfidence::Medium,
    ClaimConfidence::High,
];
const RELATIONSHIPS: [DetectorAdviceRelationship; 6] = [
    DetectorAdviceRelationship::Preserves,
    DetectorAdviceRelationship::Consolidates,
    DetectorAdviceRelationship::Narrows,
    DetectorAdviceRelationship::Sequences,
    DetectorAdviceRelationship::Defers,
    DetectorAdviceRelationship::NotActionableWithCurrentEvidence,
];
const BENEFIT_MODES: [BenefitEvidenceMode; 5] = [
    BenefitEvidenceMode::DirectMeasurement,
    BenefitEvidenceMode::BoundedExtrapolation,
    BenefitEvidenceMode::StructuralInference,
    BenefitEvidenceMode::QualitativeOnly,
    BenefitEvidenceMode::Unknown,
];
const MATERIALITIES: [Materiality; 3] = [Materiality::Low, Materiality::Medium, Materiality::High];
const DISPOSITIONS: [&str; 2] = ["deferred", "dropped"];

fn strings(description: &str) -> Value {
    json!({"type": "array", "items": {"type": "string"}, "description": description})
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn choice(values: Vec<String>) -> Value {
    json!({"type": "string", "enum": values})
}

fn described(values: Vec<String>, description: &str) -> Value {
    json!({"type": "string", "enum": values, "description": description})
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": properties,
        "required": required,
    })
}

/// The tool for `question`; `reproduces` offers a defect claim a
/// reproducing test, for a brief that names a test command.
pub(super) fn answer_tool(question: &Question, reproduces: bool) -> ToolSpec {
    let kind = question.kind;
    let mut properties = json!({
        "revise": {"type": "boolean", "description": "Set to revise the held rejected answer: each claim or recommendation sent replaces the held one with the same ref or is added, refs in remove are dropped, any other field sent replaces the held one, and everything else stays. Unset, the call is a whole new answer."},
        "remove": strings("With revise: refs of held claims or recommendations to drop."),
        "claims": {"type": "array", "items": claim(kind, &question.claim_slots, reproduces)},
    });
    if kind == QuestionKind::HotspotAssessment {
        properties["verdicts"] = json!({
            "type": "array",
            "items": object(
                json!({
                    "subject": text("A subject ID of the question, exactly as listed."),
                    "verdict": described(names(&HotspotVerdict::ALL), "How much maintenance or defect risk the file carries; benign when the signal is real but harmless."),
                }),
                &["subject", "verdict"],
            ),
            "description": "Every subject of the question once, with its verdict.",
        });
    }
    if kind != QuestionKind::UnreportedDefects {
        properties["recommendations"] = json!({"type": "array", "items": recommendation(question)});
    }
    if kind == QuestionKind::RemediationPlan {
        properties["set_aside"] = json!({
            "type": "array",
            "items": object(
                json!({
                    "recommendation_id": text("An earlier answer's recommendation ID that no step adopts."),
                    "disposition": described(DISPOSITIONS.map(String::from).to_vec(), "deferred: worth doing, not now; dropped: not worth doing, or its premise does not hold in the code."),
                    "reason": text("Why."),
                }),
                &["recommendation_id", "disposition", "reason"],
            ),
            "description": "Earlier recommendations the plan takes no step for. Every earlier recommendation is adopted by one step or listed here once.",
        });
        properties["ranking"] =
            strings("Every recommendation ref once, in the order to carry them out.");
    }
    ToolSpec {
        name: ANSWER_TOOL,
        description: "Answer the question with typed claims and recommendations. Send the whole answer in one call. A rejected answer comes back with the reasons and is held: fix it with revise set, sending only what changes.",
        parameters: object(properties, &[]),
        strict: false,
    }
}

fn claim(kind: QuestionKind, slots: &[ClaimSlot], reproduces: bool) -> Value {
    let mut properties = json!({
        "ref": text("A name for this claim, unique in the answer, such as c1."),
        "slot": described(names(slots), "What the claim is about: one of this question's claim slots."),
        "kind": described(names(&CLAIM_KINDS), "The claim's role, separate from its slot: root_cause names a cause behind findings, actionability says whether something can be acted on, recommendation_premise is a fact a recommendation rests on, expected_benefit is what a change gains."),
        "proposition": text("What the claim asserts, in one or two sentences."),
        "status": choice(names(&CLAIM_STATUSES)),
        "supporting_evidence_ids": strings("Evidence IDs shown to you in brackets (finding:, file:, symbol:, source-span:, ...) that support the claim; a source-span may narrow to lines inside one a read returned; never paths or claim IDs."),
        "counter_evidence_ids": strings("Evidence IDs shown to you that cut against it."),
        "depends_on": strings("Refs of other claims in this answer it rests on."),
        "assumptions": strings("What the claim assumes that no evidence shows."),
        "confidence": choice(names(&CONFIDENCES)),
        "imports": {
            "type": "array",
            "items": object(
                json!({
                    "from": text("A mapped file's path or file: ID, or a module's name or module: ID."),
                    "to": text("The same, for the other end."),
                    "imports": {"type": "boolean", "description": "Whether from imports to: any file of it importing any file of to."},
                }),
                &["from", "to", "imports"],
            ),
            "description": "One fact for each import the proposition states or denies between files or modules; EA checks each against the map's import edges and rejects a wrong one.",
        },
    });
    let mut required = vec![
        "ref",
        "slot",
        "kind",
        "proposition",
        "status",
        "supporting_evidence_ids",
        "confidence",
    ];
    if kind == QuestionKind::UnreportedDefects {
        properties["failure_scenario"] = text(
            "The inputs or state that make the code fail, and the wrong outcome they produce.",
        );
        required.push("failure_scenario");
        if reproduces {
            properties["reproduction"] = text("Optional: a test, in the repository's test framework, that fails while the defect stands.");
        }
    }
    object(properties, &required)
}

fn recommendation(question: &Question) -> Value {
    let plan = question.kind == QuestionKind::RemediationPlan;
    let benefit = object(
        json!({
            "description": text("The benefit."),
            "evidence_mode": choice(names(&BENEFIT_MODES)),
            "numeric_value": text("A decimal number, only with a measurement or a bounded extrapolation."),
            "unit": text("The number's unit."),
            "extrapolation_model": text("How a bounded extrapolation was made."),
            "evidence_ids": strings("Evidence IDs behind the benefit."),
        }),
        &["description", "evidence_mode", "evidence_ids"],
    );
    let alternative = object(
        json!({"summary": text("Another way to act."), "tradeoffs": strings("Its tradeoffs.")}),
        &["summary", "tradeoffs"],
    );
    let step = object(
        json!({
            "method": text("How to verify the change."),
            "expected_observation": text("What verification should show."),
            "evidence_ids": strings("Evidence IDs the step reads."),
        }),
        &["method", "expected_observation", "evidence_ids"],
    );
    let (scope, resolves, patch) = if plan {
        (
            "Evidence IDs shown to you that the change touches (finding:, file:, symbol:, module:, module-cycle:, ...), never paths.",
            "Finding IDs (finding:...) the step resolves, and the claim IDs (engineering-claim:...) of earlier unreported_defect claims it fixes.",
            "Optional unified diff that carries the change out; EA applies it to a scratch copy and re-scans. A step that adopts recommendations keeps the patch of the one that has one when this is omitted; send an empty string to drop it. A step that fixes an unreported defect carries no patch.",
        )
    } else {
        (
            "IDs from this question's Subjects or Findings lists that the change touches, exactly as listed (file:..., symbol:..., finding:...), never paths.",
            "Finding IDs (finding:...) of this question the change resolves.",
            "Optional unified diff that carries the change out; EA applies it to a scratch copy and re-scans.",
        )
    };
    let mut properties = json!({
        "ref": text("A name for this recommendation, unique in the answer, such as r1."),
        "family": choice(names(&question.recommendation_families)),
        "summary": text("What to do."),
        "scope_ids": strings(scope),
        "premises": strings("Refs of claims in this answer, or claim IDs from earlier answers, that justify it."),
        "resolves": strings(resolves),
        "detector_advice_relationship": described(names(&RELATIONSHIPS), "How the change relates to what the detectors advise for the findings it resolves; not the family."),
        "preconditions": strings("What must hold first."),
        "expected_benefits": {"type": "array", "items": benefit},
        "risks": strings("Risks of the change."),
        "costs": strings("Costs of the change."),
        "alternatives": {"type": "array", "items": alternative},
        "no_alternative_reason": text("Why there is no alternative, when none is given."),
        "verification_steps": {"type": "array", "items": step, "minItems": 1},
        "materiality": choice(names(&MATERIALITIES)),
        "materiality_basis": text("Why it matters this much."),
        "confidence": choice(names(&CONFIDENCES)),
        "patch": text(patch),
    });
    if plan {
        properties["adopts"] = strings("Recommendation IDs from earlier answers this step carries out. The step takes their content: lists are joined, materiality is the highest, confidence the lowest, and the family and relationship are theirs when they share one. A single adoption keeps its summary; merging several needs one. Fields sent here are added to or override what is adopted. A step that adopts nothing is new and needs every field.");
        return object(properties, &["ref"]);
    }
    object(
        properties,
        &[
            "ref",
            "family",
            "summary",
            "scope_ids",
            "premises",
            "resolves",
            "detector_advice_relationship",
            "verification_steps",
            "materiality",
            "materiality_basis",
            "confidence",
        ],
    )
}

/// Serialized enum names.
pub(super) fn names<T: serde::Serialize>(values: &[T]) -> Vec<String> {
    values
        .iter()
        .filter_map(|value| {
            serde_json::to_value(value)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_choice_is_a_variant_name() {
        assert_eq!(names(&CLAIM_KINDS).len(), CLAIM_KINDS.len());
        assert_eq!(names(&CLAIM_STATUSES).len(), CLAIM_STATUSES.len());
        assert_eq!(names(&CONFIDENCES).len(), CONFIDENCES.len());
        assert_eq!(names(&RELATIONSHIPS).len(), RELATIONSHIPS.len());
        assert_eq!(names(&BENEFIT_MODES).len(), BENEFIT_MODES.len());
        assert_eq!(names(&MATERIALITIES).len(), MATERIALITIES.len());
        assert_eq!(names(&HotspotVerdict::ALL).len(), HotspotVerdict::ALL.len());
        assert_eq!(
            names(&[crate::Disposition::Deferred, crate::Disposition::Dropped]),
            DISPOSITIONS
        );
    }

    #[test]
    fn only_a_defect_claim_states_a_failure_and_only_with_a_test_command_a_reproduction() {
        let properties = |kind, reproduces| {
            let claim = claim(kind, &[ClaimSlot::UnreportedDefect], reproduces);
            let required = claim["required"].clone();
            (claim["properties"].clone(), required)
        };
        let (offered, required) = properties(QuestionKind::UnreportedDefects, true);
        assert!(offered.get("reproduction").is_some());
        assert!(required
            .as_array()
            .unwrap()
            .contains(&json!("failure_scenario")));
        let (offered, _) = properties(QuestionKind::UnreportedDefects, false);
        assert!(offered.get("failure_scenario").is_some() && offered.get("reproduction").is_none());
        let (offered, _) = properties(QuestionKind::HotspotAssessment, true);
        assert!(offered.get("failure_scenario").is_none() && offered.get("reproduction").is_none());
    }
}
