use serde::{Deserialize, Serialize};

use crate::case_review::identity::case_draft_id;
use crate::StableId;

pub const ENGINEERING_CLAIM_SCHEMA_VERSION: u32 = 2;

/// What a claim is about; a question template names the slots its answer
/// may fill.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimSlot {
    Repetition,
    InputEquivalence,
    MutationBoundary,
    MaterialImpact,
    ConsumerRequirement,
    WiderOwner,
    InvalidationFeasibility,
    RetentionRisk,
    LifecycleConclusion,
    Responsibility,
    CausalOverlap,
    IndependentActionability,
    CouplingRisk,
    RemediationBoundary,
    Compatibility,
    AbstractionLevel,
    Supersession,
    PropertyConflict,
    RequiredOrdering,
    Proportionality,
    Deferral,
    HotspotRisk,
    IntendedStructure,
    StructuralViolation,
    /// A defect the scan did not report, found by reading the code.
    UnreportedDefect,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineeringClaimKind {
    RootCause,
    Actionability,
    RecommendationPremise,
    ExpectedBenefit,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimStatus {
    Substantiated,
    PartiallySubstantiated,
    NotSubstantiated,
    Blocked,
    Contested,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimConfidence {
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimDraft {
    pub slot: ClaimSlot,
    pub kind: EngineeringClaimKind,
    pub proposition: String,
    pub status: ClaimStatus,
    pub supporting_evidence_ids: Vec<String>,
    pub counter_evidence_ids: Vec<String>,
    pub dependency_claim_ids: Vec<StableId>,
    pub assumptions: Vec<String>,
    pub confidence: ClaimConfidence,
    /// For an unreported defect: the inputs or state that make the code
    /// fail, and the wrong outcome. Absent on other claims, so their IDs
    /// are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_scenario: Option<String>,
    /// For an unreported defect, when the brief names a test command: a
    /// test that fails while the defect stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reproduction: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EngineeringClaim {
    pub schema_version: u32,
    pub claim_id: StableId,
    pub case_id: StableId,
    #[serde(flatten)]
    pub content: ClaimDraft,
}

impl EngineeringClaim {
    pub fn from_draft(case_id: StableId, mut draft: ClaimDraft) -> Result<Self, String> {
        normalize(&mut draft.supporting_evidence_ids);
        normalize(&mut draft.counter_evidence_ids);
        normalize(&mut draft.dependency_claim_ids);
        draft.assumptions.sort();
        draft.assumptions.dedup();
        if draft.proposition.trim().is_empty()
            || (draft.supporting_evidence_ids.is_empty() && draft.dependency_claim_ids.is_empty())
        {
            return Err(
                "claim requires a proposition and at least one cited evidence ID or dependency"
                    .to_string(),
            );
        }
        Self::from_normalized(case_id, draft)
    }

    fn from_normalized(case_id: StableId, content: ClaimDraft) -> Result<Self, String> {
        let claim_id = case_draft_id(
            "engineering-claim",
            ENGINEERING_CLAIM_SCHEMA_VERSION,
            &case_id,
            &content,
        )
        .map_err(|error| error.to_string())?;
        Ok(Self {
            schema_version: ENGINEERING_CLAIM_SCHEMA_VERSION,
            claim_id,
            case_id,
            content,
        })
    }
}

impl std::ops::Deref for EngineeringClaim {
    type Target = ClaimDraft;

    fn deref(&self) -> &Self::Target {
        &self.content
    }
}

fn normalize<T: Ord>(values: &mut Vec<T>) {
    values.sort();
    values.dedup();
}
