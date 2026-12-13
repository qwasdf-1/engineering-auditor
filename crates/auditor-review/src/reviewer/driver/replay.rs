//! Replaying some questions of a finished review: the same questions on the
//! same subjects, asked again (after a prompt or template change) with the
//! budget shares a full run gives them, and no others, so a change can be
//! measured on the questions it is meant to move without a whole review.
//!
//! Only the questions the inputs alone decide replay: the defect search and
//! the plan are built from earlier answers, whose IDs bind the templates
//! they were asked with.

use serde::{Deserialize, Serialize};

use super::{EngineeringReview, Header, ENGINEERING_REVIEW_SCHEMA_VERSION};
use crate::{Question, QuestionKind, StableId};

/// The review to replay and the kinds of question to ask again.
pub struct Replay<'a> {
    pub review: &'a EngineeringReview,
    pub kinds: Vec<QuestionKind>,
}

/// What a replay's record says it replayed.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayRecord {
    /// The replayed review, by canonical digest.
    pub review_digest: String,
    /// The templates and prompts the replayed review was asked with.
    pub template_bundle_digest: String,
    pub prompt_bundle_id: StableId,
    pub kinds: Vec<QuestionKind>,
}

impl Replay<'_> {
    pub(super) fn record(&self) -> ReplayRecord {
        ReplayRecord {
            review_digest: self.review.digest(),
            template_bundle_digest: self.review.template_bundle_digest.clone(),
            prompt_bundle_id: self.review.prompt_bundle_id.clone(),
            kinds: self.kinds.clone(),
        }
    }

    pub(super) fn asks(&self, question: &Question) -> bool {
        self.kinds.contains(&question.kind)
    }

    /// Holds the replay to the replayed review: replayable kinds, the same
    /// inputs and configuration apart from templates and prompts, and the
    /// same questions on the same subjects.
    pub(super) fn check(
        &self,
        header: &Header,
        max_patch_checks: usize,
        questions: &[Question],
    ) -> Result<(), String> {
        if self.kinds.is_empty() {
            return Err("a replay needs at least one kind of question to ask again".to_string());
        }
        if let Some(kind) = self.kinds.iter().find(|kind| kind.is_closing()) {
            return Err(format!(
                "the {} question is built from earlier answers and does not replay; replay the hotspot, shared root cause, or architecture questions",
                kind.title()
            ));
        }
        let prior = self.review;
        let same = [
            (
                "schema version",
                prior.schema_version == ENGINEERING_REVIEW_SCHEMA_VERSION,
            ),
            ("source digest", prior.source_digest == header.source_digest),
            ("routes", prior.routes_digest == header.routes_digest),
            ("brief", prior.brief_digest == header.brief_digest),
            (
                "patch-check limit",
                prior.max_patch_checks == max_patch_checks,
            ),
        ];
        if let Some((what, _)) = same.iter().find(|(_, same)| !same) {
            return Err(format!(
                "the review to replay ran with a different {what}; a replay changes only the templates and prompts"
            ));
        }
        for kind in &self.kinds {
            let before = prior
                .questions
                .iter()
                .filter(|record| record.kind == *kind)
                .map(|record| record.subject_ids.iter().collect())
                .collect::<Vec<Vec<_>>>();
            let now = questions
                .iter()
                .filter(|question| question.kind == *kind)
                .map(|question| {
                    question
                        .subjects
                        .iter()
                        .map(|subject| &subject.id)
                        .collect()
                })
                .collect::<Vec<Vec<_>>>();
            if before != now {
                return Err(format!(
                    "the review to replay asked other {} questions",
                    kind.title()
                ));
            }
        }
        Ok(())
    }
}
