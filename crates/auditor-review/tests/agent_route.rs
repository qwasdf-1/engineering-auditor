//! The review driver on the agent route, end to end over a scan of a
//! fixture repository: a fake runtime calls EA's MCP endpoint over HTTP as
//! an agent runtime's session would, with the scripted reviewer's calls.

#[path = "reviewer/fixture.rs"]
mod fixture;
#[path = "reviewer/scripted.rs"]
mod scripted;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use auditor_review::{
    qualify_reviews, run_engineering_review, AgentBudget, AgentEvents, AgentLaunch, AgentRoute,
    AgentRuntime, AgentRuntimeKind, AgentSession, EngineeringReview, Gate, HostedConsent,
    QualificationInputs, QualifiedRoute, QuestionKind, QuestionStatus, RecommendationChecker,
    RecordedReview, ReviewQualification, ReviewRoute, ReviewSetup, StabilityPolicy,
    AGENT_ROUTE_SCHEMA_VERSION, DEFAULT_PATCH_CHECKS,
};
use fixture::{Fixture, PYTHON_APP};
use scripted::{good_answer, prompts, status, templates, Asked, Step};
use serde_json::{json, Value};

/// What the fake runtime does on one of its turns.
enum Act {
    Calls(Vec<(&'static str, Value)>),
    /// Reports a tool that is not EA's.
    Foreign(&'static str),
    /// Does nothing until stopped.
    Silent,
}

type Script = Arc<dyn Fn(&Step<'_>, &[String]) -> Act + Send + Sync>;

/// What one session saw.
#[derive(Clone, Default)]
struct Seen {
    model: String,
    tools: Vec<String>,
    results: Vec<String>,
    refused_without_token: bool,
}

struct FakeRuntime<'f> {
    questions: Asked<'f>,
    script: Script,
    sessions: Arc<Mutex<Vec<Seen>>>,
}

struct FakeSession(Arc<AtomicBool>);

impl AgentSession for FakeSession {
    fn stop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl AgentRuntime for FakeRuntime<'_> {
    fn start(
        &self,
        launch: &AgentLaunch<'_>,
        events: AgentEvents,
    ) -> Result<Box<dyn AgentSession>, String> {
        let question = self.questions.find(launch.opening);
        let (url, token, opening) = (
            launch.endpoint.to_string(),
            launch.token.to_string(),
            launch.opening.to_string(),
        );
        let (script, sessions) = (self.script.clone(), self.sessions.clone());
        let model = launch.model.to_string();
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        thread::spawn(move || {
            let mut seen = Seen {
                model,
                ..Seen::default()
            };
            seen.refused_without_token =
                post(&url, "wrong", &rpc("tools/list", json!({}))).0 == 401;
            post(
                &url,
                &token,
                &rpc("initialize", json!({"protocolVersion": "2025-06-18"})),
            );
            let listed = post(&url, &token, &rpc("tools/list", json!({}))).1;
            seen.tools = listed["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap().to_string())
                .collect();
            let mut turn = 0;
            loop {
                turn += 1;
                let step = Step {
                    question: &question,
                    turn,
                    request: 0,
                    user: &opening,
                };
                match script(&step, &seen.results) {
                    Act::Calls(calls) => {
                        for (name, arguments) in calls {
                            let params = json!({"name": name, "arguments": arguments});
                            let reply = post(&url, &token, &rpc("tools/call", params)).1;
                            let text = reply["result"]["content"][0]["text"].as_str();
                            seen.results.push(text.unwrap_or("").to_string());
                        }
                        if seen
                            .results
                            .iter()
                            .any(|text| text.contains("question is closed"))
                        {
                            break;
                        }
                    }
                    Act::Foreign(name) => {
                        events.foreign_tool(name);
                        break;
                    }
                    Act::Silent => {
                        while !stop.load(Ordering::SeqCst) {
                            thread::sleep(Duration::from_millis(20));
                        }
                        break;
                    }
                }
            }
            sessions.lock().unwrap().push(seen);
            events.finished(Ok(()));
        });
        Ok(Box::new(FakeSession(stopped)))
    }
}

fn rpc(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
}

/// One JSON-RPC POST to the endpoint: the status and the reply.
fn post(url: &str, token: &str, body: &Value) -> (u16, Value) {
    let (host, path) = url
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut stream = TcpStream::connect(host).unwrap();
    let body = body.to_string();
    write!(
        stream,
        "POST /{path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response[9..12].parse().unwrap();
    let body = response.split_once("\r\n\r\n").unwrap().1;
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn agent_route(max_tool_calls: usize, max_silence_seconds: u64) -> AgentRoute {
    AgentRoute {
        schema_version: AGENT_ROUTE_SCHEMA_VERSION,
        runtime: AgentRuntimeKind::ClaudeCode,
        model: "fake-model".to_string(),
        question_budget: AgentBudget {
            max_tool_calls,
            max_seconds: 60,
        },
        max_silence_seconds,
        provider: None,
        free_until: None,
    }
}

/// The scripted reviewer: two reads, then the answer.
fn reviewer(step: &Step<'_>, _: &[String]) -> Act {
    match step.turn {
        1 => Act::Calls(vec![
            ("findings_in", json!({"scope": "app/store/db.py"})),
            ("read_source", json!({"path": "app/core/audit.py"})),
        ]),
        _ => Act::Calls(vec![("answer_question", good_answer(step))]),
    }
}

fn agent_review(
    fixture: &Fixture,
    route: &AgentRoute,
    script: Script,
    consent: bool,
) -> (Result<EngineeringReview, String>, Vec<Seen>) {
    checked_review(fixture, route, script, consent, None)
}

fn checked_review(
    fixture: &Fixture,
    route: &AgentRoute,
    script: Script,
    consent: bool,
    checker: Option<&dyn RecommendationChecker>,
) -> (Result<EngineeringReview, String>, Vec<Seen>) {
    let runtime = FakeRuntime {
        questions: Asked::new(fixture),
        script,
        sessions: Arc::default(),
    };
    let (templates, prompts) = (templates(), prompts());
    let view = fixture.view();
    let observe = |review: &EngineeringReview| runtime.questions.observe(review);
    let review = run_engineering_review(
        &view,
        ReviewSetup {
            repo_root: &fixture.repo,
            brief: None,
            templates: &templates,
            prompts: &prompts,
            route: ReviewRoute::Agent {
                route,
                runtime: &runtime,
            },
            consent: HostedConsent {
                allow_hosted: consent,
            },
            checker,
            max_patch_checks: DEFAULT_PATCH_CHECKS,
            resume: None,
            replay: None,
            checkpoint: Some(&observe),
            progress: None,
        },
    );
    let sessions = runtime.sessions.lock().unwrap().clone();
    (review, sessions)
}

#[test]
fn an_agent_session_per_question_answers_every_question_over_ea_s_tools() {
    let fixture = Fixture::scan(PYTHON_APP);
    let route = agent_route(16, 30);
    let (review, sessions) = agent_review(&fixture, &route, Arc::new(reviewer), true);
    let review = review.unwrap();
    assert_eq!(
        status(&review),
        [QuestionStatus::Answered; 6],
        "{:#?}",
        review.questions
    );
    assert!(review.stopped.is_none());
    assert_eq!((review.calls.len(), review.spend.requests), (6, 6));
    assert!(review
        .calls
        .iter()
        .all(|call| call.target.provider_id == "claude_code"
            && call.target.model == "fake-model"
            && call.finish_reason.as_deref() == Some("answered")
            && call.failure.is_none()));
    assert!(review
        .questions
        .iter()
        .all(|question| question.target.as_ref().unwrap().provider_id == "claude_code"));
    assert_eq!(review.retrieval.len(), 12);
    assert_eq!(sessions.len(), 6);
    for seen in &sessions {
        assert!(
            seen.refused_without_token,
            "a call without the token is refused"
        );
        assert_eq!(seen.model, "fake-model");
        assert!(seen.tools.iter().any(|tool| tool == "answer_question"));
        assert!(seen.tools.iter().any(|tool| tool == "read_source"));
        // The reads come back as the direct route's tool results, and the
        // accepted answer closes the question.
        assert!(seen.results[0].contains("(evidence: ") || seen.results[1].contains("(evidence: "));
        assert!(seen.results[2].contains("question is closed"));
    }
    let text = serde_json::to_string(&review).unwrap();
    assert_eq!(
        serde_json::from_str::<EngineeringReview>(&text).unwrap(),
        review
    );
}

/// Qualifies the runs against `route`, with no brief, as they ran.
fn qualify(
    fixture: &Fixture,
    route: &AgentRoute,
    reviews: &[EngineeringReview],
) -> ReviewQualification {
    let (templates, prompts) = (templates(), prompts());
    let view = fixture.view();
    let runs = reviews
        .iter()
        .enumerate()
        .map(|(index, review)| RecordedReview {
            label: format!("run-{index}"),
            review: review.clone(),
        })
        .collect::<Vec<_>>();
    qualify_reviews(
        &QualificationInputs {
            view: &view,
            repo_root: &fixture.repo,
            brief: None,
            templates: &templates,
            prompts: &prompts,
            route: QualifiedRoute::Agent(route),
        },
        &runs,
        StabilityPolicy::default(),
        &[],
        None,
    )
    .unwrap()
}

fn failed_gates(qualification: &ReviewQualification) -> Vec<Gate> {
    qualification.runs[0]
        .gates
        .iter()
        .filter(|gate| !gate.passed)
        .map(|gate| gate.gate)
        .collect()
}

#[test]
fn agent_route_runs_qualify_against_their_agent_route() {
    let fixture = Fixture::scan(PYTHON_APP);
    let route = agent_route(16, 30);
    let review = || {
        agent_review(&fixture, &route, Arc::new(reviewer), true)
            .0
            .unwrap()
    };
    let runs = [review(), review()];
    let qualification = qualify(&fixture, &route, &runs);
    assert!(qualification.passed, "{qualification:#?}");

    // Another agent route is not the one the runs used.
    let other = agent_route(17, 30);
    assert_eq!(
        failed_gates(&qualify(&fixture, &other, &runs)),
        [Gate::Binding]
    );

    // A call to another model is not the route's.
    let mut elsewhere = runs.clone();
    elsewhere[0].calls[0].target.model = "other-model".to_string();
    assert_eq!(
        failed_gates(&qualify(&fixture, &route, &elsewhere)),
        [Gate::Budget]
    );
}

#[test]
fn the_last_tool_calls_take_only_an_answer_and_a_question_past_them_is_unanswered() {
    let fixture = Fixture::scan(PYTHON_APP);
    let route = agent_route(5, 30);
    // Reads until told to answer, then answers.
    let obedient: Script = Arc::new(|step, results| {
        if results.iter().any(|text| text.contains("nearly spent")) {
            Act::Calls(vec![("answer_question", good_answer(step))])
        } else {
            Act::Calls(vec![("read_source", json!({"path": "app/core/audit.py"}))])
        }
    });
    let (review, sessions) = agent_review(&fixture, &route, obedient, true);
    let review = review.unwrap();
    assert_eq!(status(&review), [QuestionStatus::Answered; 6]);
    // The third call of five is the one that says to answer.
    assert!(sessions[0].results[2].contains("nearly spent"));
    assert!(!sessions[0].results[1].contains("nearly spent"));

    // A reviewer that never answers runs out of calls; the review goes on.
    let reader: Script =
        Arc::new(|_, _| Act::Calls(vec![("read_source", json!({"path": "app/core/audit.py"}))]));
    let (review, sessions) = agent_review(&fixture, &route, reader, true);
    let review = review.unwrap();
    assert_eq!(status(&review), [QuestionStatus::Unanswered; 5]);
    assert!(review.stopped.is_none());
    assert_eq!(
        review.questions[0].reason.as_deref(),
        Some("the question's tool calls are spent")
    );
    assert!(sessions[0].results[3].contains("Reading is over"));
    assert!(sessions[0].results[5].contains("question is closed"));
    assert_eq!(review.calls[0].finish_reason.as_deref(), Some("spent"));
}

#[test]
fn a_foreign_tool_or_a_silent_runtime_stops_the_review() {
    let fixture = Fixture::scan(PYTHON_APP);
    let route = agent_route(16, 1);
    let foreign: Script = Arc::new(|_, _| Act::Foreign("Bash"));
    let (review, _) = agent_review(&fixture, &route, foreign, true);
    let review = review.unwrap();
    assert_eq!(status(&review), [QuestionStatus::Unanswered; 5]);
    let stopped = review.stopped.as_deref().unwrap();
    assert!(
        stopped.contains("`Bash`, a tool that is not EA's"),
        "{stopped}"
    );
    assert_eq!(review.calls.len(), 1, "no session starts after the stop");
    assert_eq!(
        review.calls[0].finish_reason.as_deref(),
        Some("foreign_tool")
    );

    let silent: Script = Arc::new(|_, _| Act::Silent);
    let (review, _) = agent_review(&fixture, &route, silent, true);
    let review = review.unwrap();
    assert_eq!(
        review.stopped.as_deref(),
        Some("the agent runtime went silent")
    );
    assert_eq!(review.calls.len(), 1);
}

/// A patch check slower than the route's silence limit.
struct SlowChecker;

impl RecommendationChecker for SlowChecker {
    fn check(&self, _: &str, cited_findings: &[String]) -> Value {
        thread::sleep(Duration::from_millis(1500));
        json!({"verdict": "verified", "step": null, "reason": null,
            "resolved_findings": cited_findings, "remaining_findings": [], "added_findings": []})
    }
}

#[test]
fn a_runtime_waiting_on_a_slow_patch_check_is_not_silent() {
    let fixture = Fixture::scan(PYTHON_APP);
    let route = agent_route(16, 1);
    const PATCH: &str = "--- a/app/core/audit.py\n+++ b/app/core/audit.py\n@@ -1,1 +1,1 @@\n-from app.store.db import Store\n+import app.store.db\n";
    let checking: Script = Arc::new(|step, results| {
        if step.question.kind == QuestionKind::SharedRootCause && results.is_empty() {
            let resolves = &step.question.finding_ids[..2];
            Act::Calls(vec![(
                "check_patch",
                json!({"patch": PATCH, "resolves": resolves}),
            )])
        } else {
            reviewer(step, results)
        }
    });
    let (review, sessions) = checked_review(&fixture, &route, checking, true, Some(&SlowChecker));
    let review = review.unwrap();
    assert!(review.stopped.is_none(), "{:?}", review.stopped);
    assert_eq!(status(&review), [QuestionStatus::Answered; 6]);
    assert_eq!(review.spend.patch_checks, 1);
    assert!(sessions
        .iter()
        .any(|seen| seen.results[0].contains("verified")));
}

#[test]
fn no_session_starts_without_hosted_consent_or_with_an_invalid_route() {
    let fixture = Fixture::scan(PYTHON_APP);
    let (error, sessions) = agent_review(&fixture, &agent_route(16, 30), Arc::new(reviewer), false);
    assert!(error.unwrap_err().contains("consent"));
    assert!(sessions.is_empty());
    let (error, sessions) = agent_review(&fixture, &agent_route(2, 30), Arc::new(reviewer), true);
    assert!(error.unwrap_err().contains("invalid agent route"));
    assert!(sessions.is_empty());
    assert!(
        AgentRoute::parse(r#"{"schema_version": 1, "runtime": "opencode"}"#)
            .unwrap_err()
            .contains("invalid agent route")
    );
}

#[test]
fn a_route_refuses_a_training_variant_a_stray_provider_and_a_bad_free_window() {
    let shipped = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tooling/live_provider/opencode_meta_ember_agent_route_v1.json"
    ))
    .unwrap();
    let route = AgentRoute::parse(&shipped).unwrap();
    assert_eq!(
        route.provider.as_ref().unwrap().api_key_env,
        "META_MODEL_API_KEY"
    );
    let refused = |edit: &dyn Fn(&mut Value)| {
        let mut value: Value = serde_json::from_str(&shipped).unwrap();
        edit(&mut value);
        AgentRoute::parse(&value.to_string()).unwrap_err()
    };
    let error = refused(&|route| route["model"] = json!("meta/muse-spark-1.3-contributor"));
    assert!(
        error.contains("may train on the review's content"),
        "{error}"
    );
    let error = refused(&|route| route["runtime"] = json!("vibe"));
    assert!(error.contains("only an OpenCode route"), "{error}");
    let error = refused(&|route| route["model"] = json!("opencode/muse-ember-1.1"));
    assert!(error.contains("`meta/model`"), "{error}");
    let error = refused(&|route| route["provider"]["base_url"] = json!("http://api.meta.ai/v1"));
    assert!(error.contains("HTTPS"), "{error}");
    let error = refused(&|route| route["free_until"] = json!("2026-12-15 23:59"));
    assert!(error.contains("YYYY-MM-DDTHH:MM:SSZ"), "{error}");
}

#[test]
fn no_session_starts_once_the_route_s_model_is_no_longer_free() {
    let fixture = Fixture::scan(PYTHON_APP);
    let mut route = agent_route(16, 30);
    route.free_until = Some("2026-01-01T00:00:00Z".to_string());
    assert!(route
        .closed()
        .unwrap()
        .contains("was free until 2026-01-01T00:00:00Z"));
    let (error, sessions) = agent_review(&fixture, &route, Arc::new(reviewer), true);
    assert!(error.unwrap_err().contains("was free until"));
    assert!(sessions.is_empty());
    route.free_until = Some("2999-12-31T23:59:59Z".to_string());
    assert_eq!(route.closed(), None);
}
