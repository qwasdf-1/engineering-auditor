//! Patch checks for one review: the reviewer's `check_patch` calls and the
//! host's check of each accepted patch. Each verdict is kept by patch
//! digest and cited findings, so a repeated patch costs no check, and the
//! review's limit counts every check its runs made.

use std::collections::{BTreeMap, BTreeSet};

use auditor_core::sha256_digest_bytes;
use serde::Deserialize;
use serde_json::{json, Value};

use super::record::{CheckRequester, EngineeringReview, PatchCheckRecord};
use super::RecommendationChecker;
use crate::{NativeToolCall, Question, QuestionAnswer, StableId, ToolSpec};

pub(super) const CHECK_TOOL: &str = "check_patch";

pub(super) struct PatchChecks<'a> {
    checker: Option<&'a dyn RecommendationChecker>,
    limit: usize,
    records: Vec<PatchCheckRecord>,
    /// Checker verdicts by patch digest and cited findings.
    cache: BTreeMap<(String, Vec<String>), Value>,
    /// Checks a resumed review's earlier run made, which count against
    /// the limit.
    prior: usize,
}

impl<'a> PatchChecks<'a> {
    pub(super) fn new(checker: Option<&'a dyn RecommendationChecker>, limit: usize) -> Self {
        Self {
            checker,
            limit,
            records: Vec::new(),
            cache: BTreeMap::new(),
            prior: 0,
        }
    }

    /// Continues a stopped review's checks.
    pub(super) fn resume(&mut self, prior: &EngineeringReview) {
        self.records = prior.patch_checks.clone();
        self.prior = prior.spend.patch_checks;
    }

    pub(super) fn limit(&self) -> usize {
        self.limit
    }

    /// Checks run so far, the earlier runs' included.
    pub(super) fn spent(&self) -> usize {
        self.prior + self.cache.len()
    }

    pub(super) fn records(&self) -> &[PatchCheckRecord] {
        &self.records
    }

    /// `check_patch`, when the review has a checker.
    pub(super) fn tool(&self) -> Option<ToolSpec> {
        self.checker.map(|_| check_tool())
    }

    /// The reviewer's `check_patch` call.
    pub(super) fn reviewer_call(&mut self, question: &Question, call: &NativeToolCall) -> String {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CheckArguments {
            patch: String,
            resolves: Vec<String>,
        }
        let arguments = match serde_json::from_value::<CheckArguments>(call.arguments.clone()) {
            Ok(arguments) => arguments,
            Err(error) => return format!("# Check refused\n\ninvalid arguments: {error}\n"),
        };
        if arguments.resolves.is_empty()
            || arguments
                .resolves
                .iter()
                .any(|id| !question.finding_ids.contains(id))
        {
            return "# Check refused\n\n`resolves` must list finding IDs of this question.\n"
                .to_string();
        }
        match self.check(question, &arguments.patch, &arguments.resolves, None) {
            Some((check, repeated)) => {
                let mut markdown = check_markdown(&check);
                if repeated {
                    markdown.push_str(REPEATED_CHECK);
                }
                markdown
            }
            None => "# Check refused\n\nThe review's patch checks are spent.\n".to_string(),
        }
    }

    /// Why an answer's patches cannot all be checked, naming each step:
    /// the review checks none, a patch resolves no finding, or the checks
    /// left are fewer than the new patches. Refused before the answer is
    /// accepted, so the reviewer can drop or fix the patch.
    pub(super) fn refusal(&self, answer: &QuestionAnswer) -> Result<(), String> {
        let mut errors = Vec::new();
        let mut new = BTreeSet::new();
        for step in &answer.recommendations {
            let Some(patch) = &step.patch else {
                continue;
            };
            let id = step.recommendation_id.as_str();
            if self.checker.is_none() {
                errors.push(format!(
                    "recommendation {id} carries a patch, but this review checks none: drop the patch"
                ));
            } else if step.affected_finding_ids.is_empty() {
                errors.push(format!(
                    "recommendation {id} carries a patch but resolves no finding: list what it resolves or drop the patch"
                ));
            } else {
                let key = key(patch, &step.affected_finding_ids);
                if !self.cache.contains_key(&key)
                    && new.insert(key)
                    && self.spent() + new.len() > self.limit
                {
                    errors.push(format!(
                        "recommendation {id} carries a patch, but the review's patch checks are spent: drop the patch, or send one {CHECK_TOOL} already checked"
                    ));
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    /// The host checks every accepted recommendation that carries a patch.
    pub(super) fn accepted(&mut self, question: &Question, answer: &QuestionAnswer) {
        for step in &answer.recommendations {
            if let Some(patch) = &step.patch {
                let check = self.check(
                    question,
                    patch,
                    &step.affected_finding_ids,
                    Some(step.recommendation_id.clone()),
                );
                if check.is_none() {
                    self.records.push(PatchCheckRecord {
                        question_id: question.question_id.clone(),
                        requested_by: CheckRequester::Host,
                        recommendation_id: Some(step.recommendation_id.clone()),
                        cited_findings: step.affected_finding_ids.clone(),
                        check: json!({"verdict": "unchecked", "reason": "the review's patch checks are spent"}),
                    });
                }
            }
        }
    }

    /// Runs (or reuses) one check and records it, saying whether it was
    /// reused; `None` once the budget is spent.
    fn check(
        &mut self,
        question: &Question,
        patch: &str,
        resolves: &[String],
        recommendation_id: Option<StableId>,
    ) -> Option<(Value, bool)> {
        let checker = self.checker?;
        let key = key(patch, resolves);
        let cited = key.1.clone();
        let (check, repeated) = match self.cache.get(&key) {
            Some(check) => (check.clone(), true),
            None if self.spent() >= self.limit => return None,
            None => {
                let check = checker.check(patch, &cited);
                self.cache.insert(key, check.clone());
                (check, false)
            }
        };
        self.records.push(PatchCheckRecord {
            question_id: question.question_id.clone(),
            requested_by: if recommendation_id.is_some() {
                CheckRequester::Host
            } else {
                CheckRequester::Reviewer
            },
            recommendation_id,
            cited_findings: cited,
            check: check.clone(),
        });
        Some((check, repeated))
    }
}

/// A check's cache key: the patch's digest and the findings it cites,
/// without their `finding:` prefix, sorted and deduplicated.
fn key(patch: &str, resolves: &[String]) -> (String, Vec<String>) {
    let cited = resolves
        .iter()
        .map(|id| id.strip_prefix("finding:").unwrap_or(id).to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    (sha256_digest_bytes(patch.as_bytes()), cited)
}

/// After a patch that did not apply: what to change before checking again.
const NOT_APPLIED: &str = "\nThe patch was not applied, so nothing was scanned. Read the lines the reason names, correct the hunk's context and removed lines to match them exactly, and check again; split a long hunk into small ones.\n";

/// After a patch identical to one already checked.
const REPEATED_CHECK: &str = "\nThis is the patch an earlier check already ran, so this is that verdict again and cost no check. Change the patch before checking it again.\n";

fn check_tool() -> ToolSpec {
    ToolSpec {
        name: CHECK_TOOL,
        description: "Check a unified diff before proposing it: EA applies it to a scratch copy, re-scans, and runs the operator's tests if any are configured. Verified means every finding it resolves is gone, none is added, and the tests pass. Each check is a full scan, and a review has few. A hunk applies only where its context and removed lines equal the file's, so copy them from a read rather than from memory and keep about three lines of context around each change.",
        parameters: json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "patch": {"type": "string", "description": "A unified diff against the repository."},
                "resolves": {"type": "array", "items": {"type": "string"}, "description": "Finding IDs (finding:...) of this question the patch resolves."},
            },
            "required": ["patch", "resolves"],
        }),
        strict: false,
    }
}

/// The checker's verdict for the reviewer.
fn check_markdown(check: &Value) -> String {
    let list = |field: &str| {
        check[field]
            .as_array()
            .map(|values| {
                values
                    .iter()
                    .take(10)
                    .map(|value| match value {
                        Value::String(text) => text.clone(),
                        other => format!(
                            "{} at {}:{}: {}",
                            other["detector"].as_str().unwrap_or("?"),
                            other["path"].as_str().unwrap_or("?"),
                            other["line"],
                            other["message"].as_str().unwrap_or("")
                        ),
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let mut markdown = format!(
        "# Patch check\n\n- **Verdict:** {}\n",
        check["verdict"].as_str().unwrap_or("unchecked")
    );
    for field in ["step", "reason"] {
        if let Some(value) = check[field].as_str() {
            markdown.push_str(&format!("- **{field}:** {value}\n"));
        }
    }
    if check["step"] == "apply" {
        markdown.push_str(NOT_APPLIED);
    }
    for (label, field) in [
        ("Resolved", "resolved_findings"),
        ("Still reported", "remaining_findings"),
        ("Added", "added_findings"),
    ] {
        let values = list(field);
        if !values.is_empty() {
            markdown.push_str(&format!("- **{label}:**\n"));
            for value in values {
                markdown.push_str(&format!("  - {}\n", value.replace('\n', " ")));
            }
        }
    }
    markdown
}
