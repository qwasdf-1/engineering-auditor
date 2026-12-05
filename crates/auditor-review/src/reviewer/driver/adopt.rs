//! A recommendation argument made into a draft. A plan step may adopt
//! earlier answers' recommendations by ID: it takes their content, joined
//! where it adopts several, and the fields it sends add to or override
//! that. A step that adopts nothing, and every other question's
//! recommendation, sends every field itself.

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::{
    ClaimConfidence, ContextualRecommendation, DetectorAdviceRelationship, ExpectedBenefit,
    Materiality, RecommendationAlternative, RecommendationDraft, RecommendationFamily, StableId,
    VerificationStep,
};

const DEFECT_PREFIX: &str = "engineering-claim:";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecommendationArgument {
    #[serde(rename = "ref")]
    pub(super) reference: String,
    #[serde(default)]
    adopts: Vec<String>,
    family: Option<RecommendationFamily>,
    summary: Option<String>,
    #[serde(default)]
    scope_ids: Vec<String>,
    #[serde(default)]
    pub(super) premises: Vec<String>,
    #[serde(default)]
    pub(super) resolves: Vec<String>,
    detector_advice_relationship: Option<DetectorAdviceRelationship>,
    #[serde(default)]
    preconditions: Vec<String>,
    #[serde(default)]
    expected_benefits: Vec<ExpectedBenefit>,
    #[serde(default)]
    risks: Vec<String>,
    #[serde(default)]
    costs: Vec<String>,
    #[serde(default)]
    alternatives: Vec<RecommendationAlternative>,
    no_alternative_reason: Option<String>,
    #[serde(default)]
    verification_steps: Vec<VerificationStep>,
    materiality: Option<Materiality>,
    materiality_basis: Option<String>,
    confidence: Option<ClaimConfidence>,
    /// Absent keeps an adopted patch; empty drops it.
    patch: Option<String>,
}

/// The draft `argument` stands for, with its premises already resolved to
/// claim IDs. `earlier` holds the recommendations a plan step may adopt;
/// it is `None` for every other question, which may adopt nothing.
pub(super) fn recommendation_draft(
    argument: RecommendationArgument,
    premise_claim_ids: Vec<StableId>,
    earlier: Option<&[&ContextualRecommendation]>,
) -> Result<RecommendationDraft, String> {
    let sources = adopted(&argument.adopts, earlier)?;
    let (affected_finding_ids, resolved_defect_ids) = match earlier {
        Some(_) => split_resolves(argument.resolves)?,
        None => (argument.resolves, Vec::new()),
    };
    if sources.is_empty() {
        let missing = [
            ("family", argument.family.is_none()),
            ("summary", argument.summary.is_none()),
            (
                "detector_advice_relationship",
                argument.detector_advice_relationship.is_none(),
            ),
            ("materiality", argument.materiality.is_none()),
            ("materiality_basis", argument.materiality_basis.is_none()),
            ("confidence", argument.confidence.is_none()),
        ]
        .into_iter()
        .filter_map(|(field, missing)| missing.then_some(field))
        .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(format!(
                "missing fields {}: a recommendation that adopts nothing sends every field",
                missing.join(", ")
            ));
        }
    } else if argument.summary.is_none() && sources.len() > 1 {
        return Err(format!(
            "it merges {} recommendations, so it needs a summary of its own",
            sources.len()
        ));
    }
    let patch = match argument.patch {
        Some(patch) if patch.trim().is_empty() => None,
        Some(patch) => Some(patch),
        None => {
            let mut patches = sources.iter().filter_map(|source| source.patch.clone());
            match (patches.next(), patches.next()) {
                (Some(patch), None) => Some(patch),
                _ => None,
            }
        }
    };
    Ok(RecommendationDraft {
        family: argument
            .family
            .or_else(|| shared(&sources, |draft| draft.family))
            .unwrap_or(RecommendationFamily::ConsolidatedRemediation),
        summary: argument
            .summary
            .or_else(|| sources.first().map(|source| source.summary.clone()))
            .unwrap_or_default(),
        scope_ids: joined(&sources, |draft| &draft.scope_ids, argument.scope_ids),
        premise_claim_ids: joined(
            &sources,
            |draft| &draft.premise_claim_ids,
            premise_claim_ids,
        ),
        affected_finding_ids: joined(
            &sources,
            |draft| &draft.affected_finding_ids,
            affected_finding_ids,
        ),
        detector_advice_relationship: argument
            .detector_advice_relationship
            .or_else(|| shared(&sources, |draft| draft.detector_advice_relationship))
            .unwrap_or(DetectorAdviceRelationship::Consolidates),
        preconditions: joined(
            &sources,
            |draft| &draft.preconditions,
            argument.preconditions,
        ),
        expected_benefits: joined(
            &sources,
            |draft| &draft.expected_benefits,
            argument.expected_benefits,
        ),
        risks: joined(&sources, |draft| &draft.risks, argument.risks),
        costs: joined(&sources, |draft| &draft.costs, argument.costs),
        alternatives: joined(&sources, |draft| &draft.alternatives, argument.alternatives),
        no_alternative_reason: argument.no_alternative_reason.or_else(|| {
            sources
                .iter()
                .find_map(|source| source.no_alternative_reason.clone())
        }),
        verification_steps: joined(
            &sources,
            |draft| &draft.verification_steps,
            argument.verification_steps,
        ),
        materiality: argument
            .materiality
            .or_else(|| sources.iter().map(|source| source.materiality).max())
            .unwrap_or(Materiality::Low),
        materiality_basis: argument.materiality_basis.unwrap_or_else(|| {
            sources
                .iter()
                .map(|source| source.materiality_basis.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        }),
        confidence: argument
            .confidence
            .or_else(|| sources.iter().map(|source| source.confidence).min())
            .unwrap_or(ClaimConfidence::Low),
        patch,
        adopted_recommendation_ids: sources
            .iter()
            .map(|source| source.recommendation_id.clone())
            .collect(),
        resolved_defect_ids: joined(
            &sources,
            |draft| &draft.resolved_defect_ids,
            resolved_defect_ids,
        ),
    })
}

/// The value every source shares, if they share one.
fn shared<T: PartialEq + Copy>(
    sources: &[&ContextualRecommendation],
    field: impl Fn(&RecommendationDraft) -> T,
) -> Option<T> {
    let first = field(&sources.first()?.content);
    sources
        .iter()
        .all(|source| field(&source.content) == first)
        .then_some(first)
}

/// The sources' lists and the step's own, each item once, in first-seen
/// order.
fn joined<T: Ord + Clone>(
    sources: &[&ContextualRecommendation],
    field: impl Fn(&RecommendationDraft) -> &Vec<T>,
    own: Vec<T>,
) -> Vec<T> {
    let mut seen = BTreeSet::new();
    sources
        .iter()
        .flat_map(|source| field(&source.content).clone())
        .chain(own)
        .filter(|item| seen.insert(item.clone()))
        .collect()
}

/// The earlier recommendations `ids` name.
fn adopted<'e>(
    ids: &[String],
    earlier: Option<&[&'e ContextualRecommendation]>,
) -> Result<Vec<&'e ContextualRecommendation>, String> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let Some(earlier) = earlier else {
        return Err("only a plan step adopts recommendations".to_string());
    };
    ids.iter()
        .map(|id| {
            earlier
                .iter()
                .copied()
                .find(|recommendation| recommendation.recommendation_id.as_str() == id)
                .ok_or_else(|| {
                    format!("adopts {id}, which is not a recommendation of an earlier answer")
                })
        })
        .collect()
}

/// A plan step's `resolves`: finding IDs, and the claim IDs of the earlier
/// unreported defects it fixes.
fn split_resolves(resolves: Vec<String>) -> Result<(Vec<String>, Vec<StableId>), String> {
    let (defects, findings): (Vec<_>, Vec<_>) = resolves
        .into_iter()
        .partition(|id| id.starts_with(DEFECT_PREFIX));
    let defects = defects
        .into_iter()
        .map(|id| {
            StableId::parse(id.clone())
                .map_err(|_| format!("resolves {id}, which is not a claim ID"))
        })
        .collect::<Result<_, _>>()?;
    Ok((findings, defects))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn id(prefix: &str, digit: char) -> StableId {
        StableId::parse(format!("{prefix}:{}", digit.to_string().repeat(64))).unwrap()
    }

    fn earlier(
        family: RecommendationFamily,
        materiality: Materiality,
        confidence: ClaimConfidence,
        finding: &str,
        patch: Option<&str>,
    ) -> ContextualRecommendation {
        ContextualRecommendation::from_draft(
            id("engineering-case", 'a'),
            RecommendationDraft {
                family,
                summary: format!("Fix {finding}."),
                scope_ids: vec![finding.to_string()],
                premise_claim_ids: vec![id("engineering-claim", 'b')],
                affected_finding_ids: vec![finding.to_string()],
                detector_advice_relationship: DetectorAdviceRelationship::Narrows,
                preconditions: Vec::new(),
                expected_benefits: Vec::new(),
                risks: vec![format!("{finding} may move")],
                costs: Vec::new(),
                alternatives: Vec::new(),
                no_alternative_reason: Some("none".to_string()),
                verification_steps: vec![VerificationStep {
                    method: "scan again".to_string(),
                    expected_observation: "gone".to_string(),
                    evidence_ids: Vec::new(),
                }],
                materiality,
                materiality_basis: format!("{finding} matters"),
                confidence,
                patch: patch.map(str::to_string),
                adopted_recommendation_ids: Vec::new(),
                resolved_defect_ids: Vec::new(),
            },
        )
        .unwrap()
    }

    fn argument(value: serde_json::Value) -> RecommendationArgument {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_step_that_adopts_takes_the_joined_content_of_what_it_adopts() {
        let first = earlier(
            RecommendationFamily::SharedRootRemediation,
            Materiality::High,
            ClaimConfidence::High,
            "finding:EA-1",
            Some("one patch"),
        );
        let second = earlier(
            RecommendationFamily::StructuralRefactor,
            Materiality::Low,
            ClaimConfidence::Low,
            "finding:EA-2",
            None,
        );
        let both = [&first, &second];
        let ids = [
            first.recommendation_id.as_str(),
            second.recommendation_id.as_str(),
        ];
        let merged = recommendation_draft(
            argument(json!({"ref": "r1", "adopts": ids, "summary": "Do both."})),
            Vec::new(),
            Some(&both),
        )
        .unwrap();
        assert_eq!(merged.summary, "Do both.");
        assert_eq!(
            merged.affected_finding_ids,
            ["finding:EA-1", "finding:EA-2"]
        );
        assert_eq!(merged.premise_claim_ids.len(), 1, "each item once");
        assert_eq!(merged.risks.len(), 2);
        assert_eq!(
            (merged.materiality, merged.confidence),
            (Materiality::High, ClaimConfidence::Low)
        );
        // No family shared, so the merge consolidates; the relationship is shared.
        assert_eq!(merged.family, RecommendationFamily::ConsolidatedRemediation);
        assert_eq!(
            merged.detector_advice_relationship,
            DetectorAdviceRelationship::Narrows
        );
        assert_eq!(
            merged.materiality_basis,
            "finding:EA-1 matters; finding:EA-2 matters"
        );
        assert_eq!(
            merged.patch.as_deref(),
            Some("one patch"),
            "the one patch is kept"
        );
        assert_eq!(
            merged.adopted_recommendation_ids,
            [
                first.recommendation_id.clone(),
                second.recommendation_id.clone()
            ]
        );

        // Fields sent override or add; an empty patch drops the adopted one.
        let single = [&first];
        let own = recommendation_draft(
            argument(json!({
                "ref": "r1",
                "adopts": [ids[0]],
                "materiality": "low",
                "resolves": ["finding:EA-3", "engineering-claim:".to_string() + &"c".repeat(64)],
                "patch": "",
            })),
            Vec::new(),
            Some(&single),
        )
        .unwrap();
        assert_eq!(
            own.summary, "Fix finding:EA-1.",
            "a single adoption keeps its summary"
        );
        assert_eq!(own.materiality, Materiality::Low);
        assert_eq!(own.affected_finding_ids, ["finding:EA-1", "finding:EA-3"]);
        assert_eq!(own.resolved_defect_ids, [id("engineering-claim", 'c')]);
        assert_eq!(own.patch, None);
    }

    #[test]
    fn what_a_step_may_not_adopt_or_leave_out_is_refused() {
        let first = earlier(
            RecommendationFamily::SharedRootRemediation,
            Materiality::High,
            ClaimConfidence::High,
            "finding:EA-1",
            None,
        );
        let second = earlier(
            RecommendationFamily::SharedRootRemediation,
            Materiality::High,
            ClaimConfidence::High,
            "finding:EA-2",
            None,
        );
        let both = [&first, &second];
        let ids = [
            first.recommendation_id.as_str(),
            second.recommendation_id.as_str(),
        ];
        let refused = |value, earlier| {
            recommendation_draft(argument(value), Vec::new(), earlier).unwrap_err()
        };
        assert!(
            refused(json!({"ref": "r1", "adopts": ids}), Some(&both[..]))
                .contains("needs a summary of its own")
        );
        assert!(refused(
            json!({"ref": "r1", "adopts": ["contextual-recommendation:x"]}),
            Some(&both[..])
        )
        .contains("not a recommendation of an earlier answer"));
        assert!(refused(json!({"ref": "r1", "adopts": [ids[0]]}), None)
            .contains("only a plan step adopts"));
        assert!(refused(json!({"ref": "r1", "summary": "New."}), Some(&both[..]))
            .contains("missing fields family, detector_advice_relationship, materiality, materiality_basis, confidence"));
        assert!(refused(
            json!({"ref": "r1", "adopts": [ids[0]], "resolves": ["engineering-claim:bad"]}),
            Some(&both[..])
        )
        .contains("not a claim ID"));
        // Outside the plan, a claim ID in resolves is not split off.
        let other = recommendation_draft(
            argument(json!({
                "ref": "r1", "family": "shared_root_remediation", "summary": "S.",
                "detector_advice_relationship": "narrows", "materiality": "low",
                "materiality_basis": "B.", "confidence": "low",
                "resolves": ["engineering-claim:bad"],
            })),
            Vec::new(),
            None,
        )
        .unwrap();
        assert_eq!(other.affected_finding_ids, ["engineering-claim:bad"]);
        assert!(other.resolved_defect_ids.is_empty());
    }
}
