//! A scripted fake provider behind the review's transport, shared by the
//! driver and qualification tests: every request goes through the provider
//! adapters, and every reply comes back in the provider's own wire format.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use auditor_review::{
    run_engineering_review, EngineeringReview, HostedConsent, ProviderConfig, ProviderProtocol,
    Question, QuestionKind, QuestionStatus, QuestionTemplateBundle, RecommendationChecker, Replay,
    ReviewBrief, ReviewPromptBundleV2, ReviewRoutesV2, ReviewSetup, RouteBudget, RouteTarget,
    TranscriptRecorder, Transport, TransportRequest, TransportResponse, V2ProviderChain,
    DEFAULT_PATCH_CHECKS, REVIEW_ROUTES_V2_SCHEMA_VERSION,
};
use serde_json::{json, Value};

use crate::fixture::Fixture;

/// What the fake model sees of one request.
pub struct Step<'a> {
    pub question: &'a Question,
    /// Replies already given in this question's conversation, plus one.
    pub turn: usize,
    /// Requests already made in the whole review.
    pub request: usize,
    pub user: &'a str,
}

pub enum Reply {
    Calls(Vec<(&'static str, Value)>),
    Text(&'static str),
    Status(u16),
    /// HTTP 429 with `Retry-After` in seconds.
    RateLimited(u64),
    /// A stream that ends after some reasoning, with no finish reason.
    CutOff,
}

pub type Script = Box<dyn Fn(&Step<'_>) -> Reply + Send + Sync>;

/// The questions a review asks, as the driver builds them: the ones the
/// inputs decide, then the closing ones, rebuilt from the answers in each
/// checkpoint the review passes on.
pub struct Asked<'f> {
    fixture: &'f Fixture,
    questions: Mutex<Vec<Question>>,
}

impl<'f> Asked<'f> {
    pub fn new(fixture: &'f Fixture) -> Self {
        Self {
            fixture,
            questions: Mutex::new(fixture.view().questions(&templates(), &[]).unwrap()),
        }
    }

    /// Rebuilds the questions from the answers `review` holds so far.
    pub fn observe(&self, review: &EngineeringReview) {
        let answers = review.answered().cloned().collect::<Vec<_>>();
        *self.questions.lock().unwrap() = self
            .fixture
            .view()
            .questions(&templates(), &answers)
            .unwrap();
    }

    /// The question a prompt asks, matched without IDs, which the prompt
    /// names by aliases.
    pub fn find(&self, prompt: &str) -> Question {
        let shown = without_ids(prompt);
        self.questions
            .lock()
            .unwrap()
            .iter()
            .find(|question| shown.contains(&without_ids(&question.markdown)))
            .expect("every request asks one known question")
            .clone()
    }
}

pub struct FakeProvider<'f> {
    pub questions: Asked<'f>,
    pub script: Script,
    pub state: Mutex<FakeState>,
}

#[derive(Default)]
pub struct FakeState {
    pub turns: HashMap<String, usize>,
    pub bodies: Vec<(String, Value)>,
    pub waits: Vec<std::time::Duration>,
}

impl<'f> FakeProvider<'f> {
    pub fn new(fixture: &'f Fixture, script: Script) -> Self {
        Self {
            questions: Asked::new(fixture),
            script,
            state: Mutex::new(FakeState::default()),
        }
    }

    pub fn bodies(&self) -> Vec<(String, Value)> {
        self.state.lock().unwrap().bodies.clone()
    }

    pub fn waits(&self) -> Vec<std::time::Duration> {
        self.state.lock().unwrap().waits.clone()
    }
}

impl Transport for FakeProvider<'_> {
    fn wait(&self, delay: std::time::Duration) {
        self.state.lock().unwrap().waits.push(delay);
    }

    fn post(&self, request: TransportRequest) -> Result<TransportResponse, String> {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let protocol = if request.url.ends_with("/responses") {
            ProviderProtocol::Responses
        } else if request.url.ends_with("/messages") {
            ProviderProtocol::Messages
        } else {
            ProviderProtocol::ChatCompletions
        };
        let user = match protocol {
            ProviderProtocol::Messages => body["messages"][0]["content"].as_str(),
            ProviderProtocol::ChatCompletions => body["messages"][1]["content"].as_str(),
            ProviderProtocol::Responses => body["input"][1]["content"].as_str(),
        }
        .unwrap()
        .to_string();
        let question = &self.questions.find(&user);
        let streams = body["stream"] == true;
        let mut state = self.state.lock().unwrap();
        state.bodies.push((request.url.clone(), body));
        let request_index = state.bodies.len() - 1;
        let turn = state
            .turns
            .get(question.question_id.as_str())
            .copied()
            .unwrap_or(0)
            + 1;
        let reply = (self.script)(&Step {
            question,
            turn,
            request: request_index,
            user: &user,
        });
        let cut_off = matches!(reply, Reply::CutOff);
        if !cut_off && !matches!(reply, Reply::Status(_) | Reply::RateLimited(_)) {
            state
                .turns
                .insert(question.question_id.as_str().to_string(), turn);
        }
        let mut response = wire(protocol, request_index, reply);
        if streams && !cut_off && response.status == 200 {
            response.body = streamed(&serde_json::from_slice(&response.body).unwrap());
        }
        Ok(response)
    }
}

/// A chat completion as the event stream a provider sends when asked to
/// stream: each tool call's arguments split across two chunks, and usage
/// in a last chunk with no choice.
fn streamed(completion: &Value) -> Vec<u8> {
    let choice = &completion["choices"][0];
    let message = &choice["message"];
    let id = &completion["id"];
    let chunk = |delta: Value, finish: Value| json!({"id": id, "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
    let mut chunks = vec![chunk(
        json!({"role": "assistant", "content": message["content"]}),
        Value::Null,
    )];
    for (index, call) in message["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let arguments = call["function"]["arguments"].as_str().unwrap();
        let (head, tail) = arguments.split_at(arguments.len() / 2);
        chunks.push(chunk(
            json!({"tool_calls": [{"index": index, "id": call["id"], "type": "function",
                "function": {"name": call["function"]["name"], "arguments": head}}]}),
            Value::Null,
        ));
        chunks.push(chunk(
            json!({"tool_calls": [{"index": index, "function": {"arguments": tail}}]}),
            Value::Null,
        ));
    }
    chunks.push(chunk(json!({}), choice["finish_reason"].clone()));
    chunks.push(json!({"id": id, "choices": [], "usage": completion["usage"]}));
    let mut body = String::new();
    for chunk in chunks {
        body.push_str(&format!("data: {chunk}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    body.into_bytes()
}

/// The reply in the provider's wire format.
pub fn wire(protocol: ProviderProtocol, index: usize, reply: Reply) -> TransportResponse {
    let (calls, text) = match reply {
        Reply::Status(status) => {
            return TransportResponse {
                status,
                body: br#"{"error":{"message":"scripted failure"}}"#.to_vec(),
                retry_after: None,
            }
        }
        Reply::RateLimited(seconds) => {
            return TransportResponse {
                status: 429,
                body: br#"{"error":{"message":"scripted failure"}}"#.to_vec(),
                retry_after: Some(std::time::Duration::from_secs(seconds)),
            }
        }
        Reply::CutOff => {
            return TransportResponse {
                status: 200,
                body: b"data: {\"choices\": [{\"index\": 0, \"delta\": {\"reasoning_content\": \"Let me\"}}]}\n\n".to_vec(),
                retry_after: None,
            }
        }
        Reply::Calls(calls) => (calls, None),
        Reply::Text(text) => (Vec::new(), Some(text)),
    };
    let id = |position: usize| format!("call_{index}_{position}");
    let body = match protocol {
        ProviderProtocol::Messages => {
            let mut content = text
                .map(|text| vec![json!({"type": "text", "text": text})])
                .unwrap_or_default();
            content.extend(calls.iter().enumerate().map(|(position, (name, input))| {
                json!({"type": "tool_use", "id": id(position), "name": name, "input": input})
            }));
            json!({
                "id": format!("msg_{index}"),
                "type": "message",
                "role": "assistant",
                "content": content,
                "stop_reason": if calls.is_empty() { "end_turn" } else { "tool_use" },
                "usage": {"input_tokens": 1000, "output_tokens": 100},
            })
        }
        ProviderProtocol::ChatCompletions => {
            let mut message = json!({"role": "assistant", "content": text});
            if !calls.is_empty() {
                message["tool_calls"] = calls
                    .iter()
                    .enumerate()
                    .map(|(position, (name, arguments))| {
                        json!({
                            "id": id(position),
                            "type": "function",
                            "function": {"name": name, "arguments": arguments.to_string()},
                        })
                    })
                    .collect();
            }
            json!({
                "id": format!("chatcmpl-{index}"),
                "choices": [{
                    "index": 0,
                    "message": message,
                    "finish_reason": if calls.is_empty() { "stop" } else { "tool_calls" },
                }],
                "usage": {"prompt_tokens": 1000, "completion_tokens": 100},
            })
        }
        ProviderProtocol::Responses => {
            let mut output = text
                .map(|text| {
                    vec![json!({
                        "type": "message",
                        "role": "assistant",
                        "content": [{"type": "output_text", "text": text}],
                    })]
                })
                .unwrap_or_default();
            output.extend(
                calls
                    .iter()
                    .enumerate()
                    .map(|(position, (name, arguments))| {
                        json!({
                            "type": "function_call",
                            "call_id": id(position),
                            "name": name,
                            "arguments": arguments.to_string(),
                        })
                    }),
            );
            json!({
                "id": format!("resp_{index}"),
                "status": "completed",
                "output": output,
                "usage": {"input_tokens": 1000, "output_tokens": 100},
            })
        }
    };
    TransportResponse {
        status: 200,
        body: serde_json::to_vec(&body).unwrap(),
        retry_after: None,
    }
}

/// A reviewer that reads the store's findings, then answers well.
pub fn reviewer(step: &Step<'_>) -> Reply {
    match step.turn {
        1 => Reply::Calls(vec![
            ("findings_in", json!({"scope": "app/store/db.py"})),
            ("read_source", json!({"path": "app/core/audit.py"})),
        ]),
        _ => Reply::Calls(vec![("answer_question", good_answer(step))]),
    }
}

/// An answer that holds to the question's kind and cites only shown IDs.
pub fn good_answer(step: &Step<'_>) -> Value {
    let question = step.question;
    let subject = |index: usize| question.subjects[index].evidence_ids[0].clone();
    let claim = |reference: &str, slot: &str, kind: &str, cites: Vec<String>| {
        json!({
            "ref": reference,
            "slot": slot,
            "kind": kind,
            "proposition": format!("{slot} holds for the cited evidence."),
            "status": "substantiated",
            "supporting_evidence_ids": cites,
            "confidence": "medium",
        })
    };
    let recommendation =
        |family: &str, scope: Vec<String>, premises: Vec<String>, resolves: Vec<String>| {
            json!({
                "ref": "r1",
                "family": family,
                "summary": "Change the code the findings point at.",
                "scope_ids": scope,
                "premises": premises,
                "resolves": resolves,
                "detector_advice_relationship": "consolidates",
                "verification_steps": [{
                    "method": "Re-scan the repository.",
                    "expected_observation": "The resolved findings are gone.",
                    "evidence_ids": [],
                }],
                "materiality": "medium",
                "materiality_basis": "The findings sit on the request path.",
                "confidence": "medium",
            })
        };
    match question.kind {
        // Each batch's first file is high risk, so the review searches it
        // for defects.
        QuestionKind::HotspotAssessment => json!({
            "claims": (0..question.subjects.len())
                .map(|index| claim(&format!("c{index}"), "hotspot_risk", "actionability", vec![subject(index)]))
                .collect::<Vec<_>>(),
            "verdicts": question.subjects.iter().enumerate().map(|(index, subject)| json!({
                "subject": subject.id,
                "verdict": if index == 0 { "high" } else { "low" },
            })).collect::<Vec<_>>(),
        }),
        QuestionKind::UnreportedDefects => {
            // A defect cites the source it fails in; without source shown,
            // the subject, which the check refuses.
            let cited = if step.user.contains("source-span:") {
                first_token(step.user, "source-span:")
            } else {
                subject(0)
            };
            let mut defect = claim("c1", "unreported_defect", "actionability", vec![cited]);
            defect["failure_scenario"] =
                json!("An item ID with a quote breaks the query and loads the wrong row.");
            json!({"claims": [defect]})
        }
        QuestionKind::SharedRootCause => {
            let findings = question.finding_ids[..2].to_vec();
            json!({
                "claims": [claim("c1", "causal_overlap", "root_cause", findings.clone())],
                "recommendations": [recommendation(
                    "shared_root_remediation",
                    vec![question.subjects[0].id.clone()],
                    vec!["c1".to_string()],
                    findings,
                )],
            })
        }
        QuestionKind::ArchitectureReview => json!({
            "claims": std::iter::once(claim("c0", "intended_structure", "actionability", vec![subject(0)]))
                .chain((1..question.subjects.len()).map(|index| {
                    claim(&format!("c{index}"), "structural_violation", "actionability", vec![subject(index)])
                }))
                .collect::<Vec<_>>(),
        }),
        // One new step, one adopting every earlier recommendation, and one
        // fixing the earlier defect, if any.
        QuestionKind::RemediationPlan => {
            let finding = first_token(step.user, "finding:");
            let mut premises = vec!["c1".to_string()];
            premises.extend(earlier_claim(step.user));
            let mut steps = vec![recommendation(
                "sequenced_remediation",
                vec![finding.clone()],
                premises,
                vec![finding.clone()],
            )];
            let earlier = earlier_recommendations(step.user);
            if !earlier.is_empty() {
                steps.push(json!({
                    "ref": "r2",
                    "adopts": earlier,
                    "summary": "Carry out the earlier recommendations together.",
                }));
            }
            if let Some(defect) = earlier_defect(step.user) {
                let mut fix = recommendation(
                    "narrowed_remediation",
                    vec![finding.clone()],
                    vec![defect.clone()],
                    vec![defect],
                );
                fix["ref"] = json!("r3");
                steps.push(fix);
            }
            let ranking = steps
                .iter()
                .map(|step| step["ref"].clone())
                .collect::<Vec<_>>();
            json!({
                "claims": [claim("c1", "required_ordering", "recommendation_premise", vec![finding])],
                "recommendations": steps,
                "ranking": ranking,
            })
        }
    }
}

/// `text` with every hash ID or alias of an aliased kind blanked out.
pub fn without_ids(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(position) = rest.find(':') {
        let (head, tail) = rest.split_at(position + 1);
        out.push_str(head);
        let aliased = [
            "file:",
            "symbol:",
            "finding:",
            "engineering-case:",
            "engineering-claim:",
            "contextual-recommendation:",
        ]
        .iter()
        .any(|kind| head.ends_with(kind));
        let id = tail
            .char_indices()
            .find(|(_, character)| !(character.is_ascii_alphanumeric() || *character == '-'))
            .map_or(tail.len(), |(end, _)| end);
        if aliased && id > 0 {
            out.push('#');
            rest = &tail[id..];
        } else {
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

pub fn first_token(text: &str, prefix: &str) -> String {
    let start = text
        .find(prefix)
        .unwrap_or_else(|| panic!("no {prefix} in the request"));
    text[start..]
        .split(|character: char| character == ']' || character == ',' || character.is_whitespace())
        .next()
        .unwrap()
        .to_string()
}

/// The earlier recommendation IDs the plan is shown, in order.
pub fn earlier_recommendations(user: &str) -> Vec<String> {
    user.match_indices("recommendation contextual-recommendation:")
        .map(|(start, _)| {
            first_token(
                &user[start + "recommendation ".len()..],
                "contextual-recommendation:",
            )
        })
        .collect()
}

/// The claim ID of an earlier unreported defect the plan is shown.
pub fn earlier_defect(user: &str) -> Option<String> {
    user.match_indices("claim engineering-claim:")
        .find(|(start, _)| {
            user[*start..]
                .lines()
                .next()
                .is_some_and(|row| row.contains("(unreported_defect,"))
        })
        .map(|(start, _)| first_token(&user[start + "claim ".len()..], "engineering-claim:"))
}

/// A claim ID from the earlier answers the plan is shown.
pub fn earlier_claim(user: &str) -> Option<String> {
    user.find("claim engineering-claim:")
        .map(|start| first_token(&user[start + "claim ".len()..], "engineering-claim:"))
}

pub fn templates() -> QuestionTemplateBundle {
    QuestionTemplateBundle::checked_in().unwrap()
}

pub fn prompts() -> ReviewPromptBundleV2 {
    ReviewPromptBundleV2::parse(include_str!(
        "../../../../config/auditor/review-prompt-bundle-v2.json"
    ))
    .unwrap()
}

pub fn budget(max_requests: usize) -> RouteBudget {
    RouteBudget {
        max_requests,
        max_input_bytes: 8 * 1024 * 1024,
        max_output_tokens: 8192,
        timeout_ms: 60_000,
        max_cost_microusd: 1_000_000,
        allow_unknown_cost: true,
    }
}

/// Routes over one fake provider per protocol, in `targets` order.
pub fn routes(
    targets: &[(&str, ProviderProtocol)],
    review: usize,
    question: usize,
) -> ReviewRoutesV2 {
    let providers = targets
        .iter()
        .map(|(id, protocol)| {
            let mut provider = ProviderConfig::openai_compatible(
                *id,
                "https://fake.invalid/v1",
                None::<String>,
                vec!["fake-model".to_string()],
            );
            provider.model_protocols = BTreeMap::from([("fake-model".to_string(), *protocol)]);
            provider
        })
        .collect();
    let routes = ReviewRoutesV2 {
        schema_version: REVIEW_ROUTES_V2_SCHEMA_VERSION,
        providers,
        single_reviewer: V2ProviderChain {
            targets: targets
                .iter()
                .map(|(id, _)| RouteTarget {
                    provider_id: id.to_string(),
                    model: "fake-model".to_string(),
                })
                .collect(),
        },
        review_budget: budget(review),
        question_budget: budget(question),
    };
    routes.validate().unwrap();
    routes
}

pub struct Run {
    pub review: EngineeringReview,
    pub bodies: Vec<(String, Value)>,
    /// Every wait the driver asked the transport for.
    pub waits: Vec<std::time::Duration>,
    pub transcript: TranscriptRecorder,
}

pub fn run(
    fixture: &Fixture,
    routes: &ReviewRoutesV2,
    script: Script,
    checker: Option<&dyn RecommendationChecker>,
) -> Run {
    resumable_run(fixture, routes, script, checker, None, None).unwrap()
}

/// A run and the progress lines it reported.
pub fn logged_run(
    fixture: &Fixture,
    routes: &ReviewRoutesV2,
    script: Script,
) -> (Run, Vec<String>) {
    let lines = Mutex::new(Vec::new());
    let progress = |line: &str| lines.lock().unwrap().push(line.to_string());
    let run = traced_run(
        fixture,
        routes,
        script,
        None,
        Continuing::default(),
        None,
        Some(&progress),
    )
    .unwrap();
    (run, lines.into_inner().unwrap())
}

/// A run that may resume a stopped review and checkpoint after each
/// question; the driver's error when it refuses to resume.
pub fn resumable_run(
    fixture: &Fixture,
    routes: &ReviewRoutesV2,
    script: Script,
    checker: Option<&dyn RecommendationChecker>,
    resume: Option<&EngineeringReview>,
    checkpoint: Option<&dyn Fn(&EngineeringReview)>,
) -> Result<Run, String> {
    let continuing = Continuing {
        resume,
        replay: None,
    };
    traced_run(
        fixture, routes, script, checker, continuing, checkpoint, None,
    )
}

/// A replay of some questions of `replay.review`, which may resume a
/// stopped replay.
pub fn replayed_run(
    fixture: &Fixture,
    routes: &ReviewRoutesV2,
    script: Script,
    replay: &Replay<'_>,
    resume: Option<&EngineeringReview>,
    checkpoint: Option<&dyn Fn(&EngineeringReview)>,
) -> Result<Run, String> {
    let continuing = Continuing {
        resume,
        replay: Some(replay),
    };
    traced_run(fixture, routes, script, None, continuing, checkpoint, None)
}

/// What a run continues from: a stopped review to resume, a finished one to
/// replay questions of, or both (a stopped replay).
#[derive(Default)]
struct Continuing<'a> {
    resume: Option<&'a EngineeringReview>,
    replay: Option<&'a Replay<'a>>,
}

fn traced_run(
    fixture: &Fixture,
    routes: &ReviewRoutesV2,
    script: Script,
    checker: Option<&dyn RecommendationChecker>,
    Continuing { resume, replay }: Continuing<'_>,
    checkpoint: Option<&dyn Fn(&EngineeringReview)>,
    progress: Option<&dyn Fn(&str)>,
) -> Result<Run, String> {
    let provider = FakeProvider::new(fixture, script);
    if let Some(review) = resume {
        provider.questions.observe(review);
    }
    let observe = |review: &EngineeringReview| {
        provider.questions.observe(review);
        if let Some(checkpoint) = checkpoint {
            checkpoint(review);
        }
    };
    let transcript = TranscriptRecorder::enabled();
    let templates = templates();
    let prompts = prompts();
    let brief = ReviewBrief::general();
    let view = fixture.view();
    let review = run_engineering_review(
        &view,
        ReviewSetup {
            repo_root: &fixture.repo,
            brief: Some(&brief),
            templates: &templates,
            prompts: &prompts,
            route: auditor_review::ReviewRoute::Direct {
                routes,
                transport: &provider,
                transcript: &transcript,
            },
            consent: HostedConsent { allow_hosted: true },
            checker,
            max_patch_checks: DEFAULT_PATCH_CHECKS,
            resume,
            replay,
            checkpoint: Some(&observe),
            progress,
        },
    )?;
    Ok(Run {
        review,
        bodies: provider.bodies(),
        waits: provider.waits(),
        transcript,
    })
}

pub fn status(review: &EngineeringReview) -> Vec<QuestionStatus> {
    review
        .questions
        .iter()
        .map(|question| question.status)
        .collect()
}

pub struct FakeChecker {
    pub checked: Mutex<Vec<(String, Vec<String>)>>,
}

impl RecommendationChecker for FakeChecker {
    fn check(&self, patch: &str, cited_findings: &[String]) -> Value {
        self.checked
            .lock()
            .unwrap()
            .push((patch.to_string(), cited_findings.to_vec()));
        json!({
            "verdict": "verified",
            "step": null,
            "reason": null,
            "resolved_findings": cited_findings,
            "remaining_findings": [],
            "added_findings": [],
        })
    }
}
