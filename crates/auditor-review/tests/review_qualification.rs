//! The qualification harness over recorded reviews of a fixture scan: the
//! scripted reviewer's runs pass every gate and agree, and each kind of
//! defect, written into a recorded run, fails the gate that owns it.

#[path = "reviewer/fixture.rs"]
mod fixture;
#[path = "reviewer/scripted.rs"]
mod scripted;

use auditor_review::{
    qualify_reviews, usefulness_sheet, EngineeringReview, Gate, ItemKind, Novelty,
    ProviderProtocol, QualificationInputs, QualifiedRoute, QuestionKind, RecordedReview,
    ReviewBrief, ReviewQualification, ReviewRoutesV2, ScoreCheck, StabilityPolicy,
    UsefulnessScores, UsefulnessSheet, UsefulnessStatus,
};
use fixture::{Fixture, PYTHON_APP};
use scripted::{
    good_answer, prompts, resumable_run, reviewer, routes, run, templates, FakeChecker, Reply,
    Script,
};
use serde_json::{json, Value};

fn fake_routes() -> ReviewRoutesV2 {
    routes(&[("fake", ProviderProtocol::Messages)], 32, 8)
}

fn qualify(
    fixture: &Fixture,
    routes: &ReviewRoutesV2,
    reviews: &[EngineeringReview],
    sheets: &[UsefulnessSheet],
) -> Result<ReviewQualification, String> {
    qualify_with_bar(fixture, routes, reviews, sheets, None)
}

fn qualify_with_bar(
    fixture: &Fixture,
    routes: &ReviewRoutesV2,
    reviews: &[EngineeringReview],
    sheets: &[UsefulnessSheet],
    min_defect_correctness: Option<f64>,
) -> Result<ReviewQualification, String> {
    let view = fixture.view();
    let brief = ReviewBrief::general();
    let (templates, prompts) = (templates(), prompts());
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
            brief: Some(&brief),
            templates: &templates,
            prompts: &prompts,
            route: QualifiedRoute::Direct(routes),
        },
        &runs,
        StabilityPolicy::default(),
        sheets,
        min_defect_correctness,
    )
}

/// The gates the first run failed.
fn failed(qualification: &ReviewQualification) -> Vec<Gate> {
    qualification.runs[0]
        .gates
        .iter()
        .filter(|gate| !gate.passed)
        .map(|gate| gate.gate)
        .collect()
}

fn good_review(fixture: &Fixture) -> EngineeringReview {
    run(fixture, &fake_routes(), Box::new(reviewer), None).review
}

/// The review with `change` applied to its JSON form.
fn tampered(review: &EngineeringReview, change: impl FnOnce(&mut Value)) -> EngineeringReview {
    let mut value = serde_json::to_value(review).unwrap();
    change(&mut value);
    serde_json::from_value(value).unwrap()
}

#[test]
fn two_scripted_runs_pass_every_gate_and_agree() {
    let fixture = Fixture::scan(PYTHON_APP);
    let reviews = [good_review(&fixture), good_review(&fixture)];
    let qualification = qualify(&fixture, &fake_routes(), &reviews, &[]).unwrap();
    assert!(qualification.passed, "{qualification:#?}");
    for run in &qualification.runs {
        assert_eq!((run.questions, run.answered), (6, 6));
        assert_eq!(
            run.gates.iter().map(|gate| gate.gate).collect::<Vec<_>>(),
            [
                Gate::Binding,
                Gate::Coverage,
                Gate::Citations,
                Gate::Contradictions,
                Gate::PatchChecks,
                Gate::Budget
            ]
        );
    }
    let pair = &qualification.stability.pairs[0];
    assert_eq!(pair.runs, [0, 1]);
    assert!(pair
        .hotspots
        .iter()
        .all(|overlap| overlap.shared == overlap.compared && overlap.compared > 0));
    assert!(pair
        .plan
        .as_ref()
        .is_some_and(|plan| plan.shared == plan.compared && plan.compared > 0));
    assert!(qualification.usefulness.is_none());

    let text = serde_json::to_string(&qualification).unwrap();
    assert_eq!(
        serde_json::from_str::<ReviewQualification>(&text).unwrap(),
        qualification
    );
}

/// Answers at once, before reading anything, citing the first source span
/// attached to the question; a change to unread lines is shown their
/// source and answered again.
fn cites_attached_source(step: &scripted::Step<'_>) -> Reply {
    let mut answer = good_answer(step);
    let span = step
        .user
        .find("[source-span:")
        .map(|start| scripted::first_token(&step.user[start + 1..], "source-span:"));
    if let (Some(span), Some(claims)) = (span, answer["claims"].as_array_mut()) {
        claims[0]["supporting_evidence_ids"]
            .as_array_mut()
            .unwrap()
            .push(json!(span));
    }
    Reply::Calls(vec![("answer_question", answer)])
}

#[test]
fn citations_of_the_attached_and_unread_source_pass() {
    let fixture = Fixture::scan(PYTHON_APP);
    let routes = fake_routes();
    let review = run(&fixture, &routes, Box::new(cites_attached_source), None).review;
    let cited = review
        .answered()
        .flat_map(|answer| &answer.claims)
        .flat_map(|claim| &claim.supporting_evidence_ids)
        .filter(|id| id.starts_with("source-span:"))
        .count();
    assert!(cited > 0, "the questions carry attached source");
    let qualification = qualify(&fixture, &routes, &[review.clone(), review], &[]).unwrap();
    assert!(qualification.passed, "{qualification:#?}");

    // Twenty functions of about 3 KiB with findings: the plan resolves
    // findings no question showed, and each rejection brings what fits.
    let padding = "x".repeat(3000);
    let many = (0..20)
        .map(|index| {
            format!("def f{index}(event, value):\n    \"\"\"{padding}\"\"\"\n    try:\n        print(event, value)\n    except:\n        pass\n\n\n")
        })
        .collect::<String>();
    let mut files = PYTHON_APP.to_vec();
    files.push(("app/core/many.py", many.as_str()));
    let fixture = Fixture::scan(&files);
    // The plan resolves every finding; with `span`, its first claim also
    // cites that span.
    let plan_script = |span: Option<String>| -> Script {
        Box::new(move |step| {
            let mut answer = good_answer(step);
            if step.question.kind == QuestionKind::RemediationPlan {
                answer["recommendations"][0]["resolves"] = json!(step.question.finding_ids);
                if let Some(span) = &span {
                    answer["claims"][0]["supporting_evidence_ids"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(span));
                }
            }
            Reply::Calls(vec![("answer_question", answer)])
        })
    };
    // The span only the last rejection showed.
    let bodies = run(&fixture, &routes, plan_script(None), None).bodies;
    let last = bodies
        .iter()
        .rev()
        .map(|(_, body)| body.to_string())
        .find(|body| body.contains("Source of the lines to change"))
        .unwrap();
    let section = &last[last.rfind("Source of the lines to change").unwrap()..];
    let span = scripted::first_token(
        &section[section.find("[source-span:").unwrap() + 1..],
        "source-span:",
    );
    let review = run(&fixture, &routes, plan_script(Some(span.clone())), None).review;
    let plan = review.questions.last().unwrap();
    let answer = plan
        .answer
        .as_ref()
        .expect("the plan is answered once its lines are shown");
    assert!(plan.rejected_answers.len() >= 2, "{plan:#?}");
    assert!(answer.claims[0].supporting_evidence_ids.contains(&span));
    let qualification = qualify(&fixture, &routes, &[review.clone(), review], &[]).unwrap();
    assert!(qualification.passed, "{qualification:#?}");
}

#[test]
fn a_review_resumed_after_an_outage_passes_every_gate() {
    let fixture = Fixture::scan(PYTHON_APP);
    let routes = fake_routes();
    // Eleven failed requests for the root-cause question stop the review;
    // they count against neither its request budget nor the review's.
    let down: Script = Box::new(|step| match step.question.kind {
        QuestionKind::SharedRootCause => Reply::Status(503),
        _ => reviewer(step),
    });
    let stopped = run(&fixture, &routes, down, None).review;
    assert!(stopped.stopped.is_some());
    let resumed = resumable_run(
        &fixture,
        &routes,
        Box::new(reviewer),
        None,
        Some(&stopped),
        None,
    )
    .unwrap()
    .review;
    assert!(resumed.questions[2].requests > routes.question_budget.max_requests);
    let qualification = qualify(&fixture, &routes, &[resumed, good_review(&fixture)], &[]).unwrap();
    assert!(qualification.passed, "{qualification:#?}");
}

#[test]
fn each_recorded_defect_fails_the_gate_that_owns_it() {
    let fixture = Fixture::scan(PYTHON_APP);
    let good = good_review(&fixture);
    let routes = fake_routes();
    let gates = |review: EngineeringReview| {
        failed(&qualify(&fixture, &routes, &[review, good.clone()], &[]).unwrap())
    };

    let made_up = tampered(&good, |value| {
        value["questions"][0]["answer"]["claims"][0]["supporting_evidence_ids"] =
            json!(["finding:EA-made-up"]);
    });
    assert_eq!(gates(made_up), [Gate::Citations]);

    // The architecture answer decides no later question, so only coverage
    // fails; a blanked answer the closing questions were built from would
    // fail binding too.
    let unanswered = tampered(&good, |value| {
        value["questions"][3]["answer"] = Value::Null;
        value["questions"][3]["status"] = json!("unanswered");
    });
    assert_eq!(gates(unanswered), [Gate::Coverage]);
    let rootless = tampered(&good, |value| {
        value["questions"][2]["answer"] = Value::Null;
        value["questions"][2]["status"] = json!("unanswered");
    });
    assert_eq!(gates(rootless), [Gate::Binding, Gate::Coverage]);

    let both_ways = tampered(&good, |value| {
        let claim = &mut value["questions"][0]["answer"]["claims"][0];
        claim["counter_evidence_ids"] = claim["supporting_evidence_ids"].clone();
    });
    assert!(gates(both_ways).contains(&Gate::Contradictions));

    let (finding, key, measured) = measured_value(&fixture, &good);
    let misquote = tampered(&good, |value| {
        let claim = &mut value["questions"][5]["answer"]["claims"][0];
        claim["supporting_evidence_ids"] = json!([finding]);
        claim["proposition"] = json!(format!("Its {key} is {}.", measured + 7.0));
    });
    assert!(gates(misquote).contains(&Gate::Contradictions));

    let overspent = tampered(&good, |value| {
        value["spend"]["requests"] = json!(good.spend.requests + 1);
    });
    assert_eq!(gates(overspent), [Gate::Budget]);

    let other_routes = scripted::routes(&[("elsewhere", ProviderProtocol::Messages)], 32, 8);
    let qualification =
        qualify(&fixture, &other_routes, &[good.clone(), good.clone()], &[]).unwrap();
    assert_eq!(failed(&qualification), [Gate::Binding, Gate::Budget]);
    assert!(!qualification.passed);
}

/// A plan finding the report measured, one of its specific numeric
/// evidence keys, and the value.
fn measured_value(fixture: &Fixture, review: &EngineeringReview) -> (String, String, f64) {
    let plan = review.questions[5].answer.as_ref().unwrap();
    let cited = &plan.claims[0].supporting_evidence_ids[0];
    fixture.report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| format!("finding:{}", finding["id"].as_str().unwrap()) == *cited)
        .chain(fixture.report["findings"].as_array().unwrap())
        .find_map(|finding| {
            let (key, value) = finding["evidence"]
                .as_object()?
                .iter()
                .find(|(key, value)| key.contains('_') && value.is_number())?;
            Some((
                format!("finding:{}", finding["id"].as_str()?),
                key.replace('_', " "),
                value.as_f64()?,
            ))
        })
        .expect("a finding with a measured value")
}

const PATCH: &str = "--- a/app/core/audit.py\n+++ b/app/core/audit.py\n@@ -1,1 +1,1 @@\n-from app.store.db import Store\n+import app.store.db\n";

#[test]
fn an_accepted_patch_must_carry_the_hosts_verdict() {
    let fixture = Fixture::scan(PYTHON_APP);
    let routes = fake_routes();
    let script: Script = Box::new(|step| match (step.question.kind, step.turn) {
        (QuestionKind::SharedRootCause, 2) => {
            let mut answer = good_answer(step);
            answer["recommendations"][0]["patch"] = json!(PATCH);
            Reply::Calls(vec![("answer_question", answer)])
        }
        _ => reviewer(step),
    });
    let checker = FakeChecker {
        checked: Default::default(),
    };
    let checked = run(&fixture, &routes, script, Some(&checker)).review;
    let reviews = [checked.clone(), good_review(&fixture)];
    assert_eq!(
        failed(&qualify(&fixture, &routes, &reviews, &[]).unwrap()),
        []
    );

    let unchecked = tampered(&checked, |value| value["patch_checks"] = json!([]));
    let qualification =
        qualify(&fixture, &routes, &[unchecked, good_review(&fixture)], &[]).unwrap();
    assert_eq!(failed(&qualification), [Gate::PatchChecks]);
    let gate = &qualification.runs[0].gates[4];
    assert!(
        gate.failures[0].ends_with("patch was never checked"),
        "{gate:?}"
    );
}

#[test]
fn runs_must_agree_and_one_run_is_not_enough() {
    let fixture = Fixture::scan(PYTHON_APP);
    let good = good_review(&fixture);
    let routes = fake_routes();
    let alone = qualify(&fixture, &routes, std::slice::from_ref(&good), &[]).unwrap();
    assert!(failed(&alone).is_empty());
    assert!(!alone.stability.passed && !alone.passed);

    let silent = tampered(&good, |value| {
        value["questions"][5]["answer"] = Value::Null;
        value["questions"][5]["status"] = json!("unanswered");
    });
    let disagreeing = qualify(&fixture, &routes, &[good.clone(), silent], &[]).unwrap();
    assert!(disagreeing
        .stability
        .failures
        .iter()
        .any(|failure| failure.contains("only one answered")));

    let elsewhere = tampered(&good, |value| {
        for step in value["questions"][5]["answer"]["recommendations"]
            .as_array_mut()
            .unwrap()
        {
            step["affected_finding_ids"] = json!(["EA-elsewhere"]);
        }
    });
    let plans = qualify(&fixture, &routes, &[good, elsewhere], &[]).unwrap();
    assert_eq!(plans.stability.pairs[0].plan.as_ref().unwrap().shared, 0);
    assert!(!plans.stability.passed);
}

fn scores(novelty: Novelty) -> UsefulnessScores {
    UsefulnessScores {
        correct: true,
        specific: true,
        actionable: true,
        novelty,
    }
}

#[test]
fn usefulness_counts_only_corroborated_and_final_scores() {
    let fixture = Fixture::scan(PYTHON_APP);
    let good = good_review(&fixture);
    let routes = fake_routes();
    let blank = usefulness_sheet(&good);
    assert_eq!(blank.review_digest, good.digest());
    assert!(blank.items.len() >= 6);
    assert!(blank
        .items
        .iter()
        .all(|item| item.status == UsefulnessStatus::Pending && item.scores.is_none()));
    assert!(blank.items[0]
        .text
        .starts_with("hotspot_risk (substantiated): "));
    let recommendation = blank
        .items
        .iter()
        .find(|item| item.text.starts_with("shared_root_remediation: "))
        .unwrap();
    assert_eq!(recommendation.patch_verdict, None);

    let check = |scorer: &str, novelty| ScoreCheck {
        scorer: scorer.to_string(),
        scores: scores(novelty),
        reason: "read the cited code".to_string(),
    };
    let mut sheet = blank.clone();
    let items = &mut sheet.items;
    items[0].status = UsefulnessStatus::PreLabel;
    items[0].scores = Some(scores(Novelty::BeyondReport));
    items[0].scorer = Some("model:judge-a".to_string());
    items[0].checks = vec![check("model:judge-b", Novelty::Restates)];
    items[1].status = UsefulnessStatus::Corroborated;
    items[1].scores = Some(scores(Novelty::BeyondReport));
    items[1].scorer = Some("model:judge-a".to_string());
    items[1].checks = vec![check("model:judge-b", Novelty::BeyondReport)];
    items[2].status = UsefulnessStatus::Final;
    items[2].scores = Some(scores(Novelty::Restates));
    items[2].scorer = Some("human:operator".to_string());
    items[3].status = UsefulnessStatus::Final;
    items[3].scores = Some(scores(Novelty::AddsDetail));
    items[3].scorer = Some("human:operator".to_string());

    let reviews = [good.clone(), good_review(&fixture)];
    let summary = qualify(&fixture, &routes, &reviews, &[sheet.clone()])
        .unwrap()
        .usefulness
        .unwrap();
    assert_eq!(
        (
            summary.sheets,
            summary.items,
            summary.pending,
            summary.pre_label,
            summary.disputed
        ),
        (1, blank.items.len(), blank.items.len() - 4, 1, 1)
    );
    assert_eq!(
        (summary.corroborated, summary.final_scores, summary.counted),
        (1, 2, 3)
    );
    assert_eq!((summary.useful, summary.correct), (2, 3));
    assert_eq!(
        (
            summary.adds_detail,
            summary.beyond_report,
            summary.useful_beyond_report
        ),
        (1, 1, 1)
    );

    let mut by_reviewer = sheet.clone();
    by_reviewer.items[1].checks = vec![check("model:fake-model", Novelty::BeyondReport)];
    let error = qualify(&fixture, &routes, &reviews, &[by_reviewer]).unwrap_err();
    assert!(error.contains("ran the review"), "{error}");

    let mut self_corroborated = sheet.clone();
    self_corroborated.items[1].checks = vec![check("model:judge-a", Novelty::BeyondReport)];
    assert!(qualify(&fixture, &routes, &reviews, &[self_corroborated]).is_err());

    let mut restated = sheet.clone();
    restated.items[0].text.push_str(" (and more)");
    let error = qualify(&fixture, &routes, &reviews, &[restated]).unwrap_err();
    assert!(
        error.contains("does not list that review's items"),
        "{error}"
    );

    let other = tampered(&good, |value| value["stopped"] = json!("elsewhere"));
    let error = qualify(&fixture, &routes, &[other.clone(), other], &[sheet]).unwrap_err();
    assert!(error.contains("not given"), "{error}");
}

#[test]
fn defects_are_held_to_their_own_correctness_bar() {
    let fixture = Fixture::scan(PYTHON_APP);
    let good = good_review(&fixture);
    let routes = fake_routes();
    let reviews = [good.clone(), good_review(&fixture)];
    let blank = usefulness_sheet(&good);
    let defect = blank
        .items
        .iter()
        .position(|item| item.item == ItemKind::Defect)
        .expect("the defect search found one");
    assert!(blank.items[defect].text.contains(" Fails when: "));
    let scored = |correct: bool| {
        let mut sheet = blank.clone();
        let item = &mut sheet.items[defect];
        item.status = UsefulnessStatus::Final;
        item.scores = Some(UsefulnessScores {
            correct,
            ..scores(Novelty::BeyondReport)
        });
        item.scorer = Some("human:operator".to_string());
        sheet
    };
    let bar = |sheets: &[UsefulnessSheet], bar| {
        qualify_with_bar(&fixture, &routes, &reviews, sheets, bar).unwrap()
    };

    let real = bar(&[scored(true)], Some(1.0));
    let summary = real.usefulness.as_ref().unwrap();
    assert_eq!((summary.defects, summary.defects_correct), (1, 1));
    assert_eq!(
        summary.counted, 0,
        "a defect is not counted as a general item"
    );
    assert!(real.passed, "{real:#?}");

    let wrong = bar(&[scored(false)], Some(0.5));
    assert!(!wrong.passed && wrong.stability.passed);
    assert!(bar(&[scored(false)], None).passed, "no bar, no defect gate");
    assert!(!bar(&[], Some(0.5)).passed, "a bar needs scored defects");
}

#[test]
fn hotspot_verdicts_must_agree_between_runs() {
    let fixture = Fixture::scan(PYTHON_APP);
    let good = good_review(&fixture);
    let routes = fake_routes();
    // The scripted runs judge each batch's first file high and the rest
    // low; benign is two steps from high and agrees with low.
    let judged = |verdict: &str| {
        tampered(&good, |value| {
            for verdict_row in value["questions"][0]["answer"]["verdicts"]
                .as_array_mut()
                .unwrap()
            {
                verdict_row["verdict"] = json!(verdict);
            }
        })
    };
    let benign = qualify(&fixture, &routes, &[good.clone(), judged("benign")], &[]).unwrap();
    let hotspots = &benign.stability.pairs[0].hotspots[0];
    assert_eq!((hotspots.shared, hotspots.compared), (2, 3));
    assert!(benign.stability.passed, "{:?}", benign.stability.failures);
    let swapped = tampered(&good, |value| {
        let verdicts = value["questions"][0]["answer"]["verdicts"]
            .as_array_mut()
            .unwrap();
        verdicts[0]["verdict"] = json!("benign");
        for row in &mut verdicts[1..] {
            row["verdict"] = json!("high");
        }
    });
    let disagreeing = qualify(&fixture, &routes, &[good, swapped], &[]).unwrap();
    assert_eq!(disagreeing.stability.pairs[0].hotspots[0].shared, 0);
    assert!(!disagreeing.stability.passed);
}
