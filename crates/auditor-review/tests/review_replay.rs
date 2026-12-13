//! Replaying some questions of a finished review, end to end over a scan of
//! a fixture repository with the scripted fake provider.

#[path = "reviewer/fixture.rs"]
mod fixture;
#[path = "reviewer/scripted.rs"]
mod scripted;

use std::sync::Mutex;

use auditor_review::{
    EngineeringReview, ProviderProtocol, QuestionKind, QuestionStatus, Replay, ReplayRecord,
};
use fixture::{Fixture, PYTHON_APP};
use scripted::{replayed_run, reviewer, routes, run, Run};

#[test]
fn a_replay_asks_only_the_named_questions_again_and_resumes_after_a_stop() {
    let fixture = Fixture::scan(PYTHON_APP);
    let routes = routes(&[("fake", ProviderProtocol::Messages)], 32, 8);
    let full = run(&fixture, &routes, Box::new(reviewer), None).review;
    let replay = Replay {
        review: &full,
        kinds: vec![
            QuestionKind::HotspotAssessment,
            QuestionKind::ArchitectureReview,
        ],
    };
    let checkpoints = Mutex::new(Vec::new());
    let keep = |review: &EngineeringReview| checkpoints.lock().unwrap().push(review.clone());
    let Run {
        review: replayed,
        bodies,
        ..
    } = replayed_run(
        &fixture,
        &routes,
        Box::new(reviewer),
        &replay,
        None,
        Some(&keep),
    )
    .unwrap();

    // The two hotspot questions and the architecture review, on the same
    // subjects, two requests each; the root cause question and the closing
    // questions are not asked.
    let asked = |review: &EngineeringReview| {
        review
            .questions
            .iter()
            .map(|question| (question.question_id.clone(), question.status))
            .collect::<Vec<_>>()
    };
    let expected = [0, 1, 3].map(|index| {
        (
            full.questions[index].question_id.clone(),
            QuestionStatus::Answered,
        )
    });
    assert_eq!(asked(&replayed), expected);
    assert_eq!(bodies.len(), 6);
    assert_eq!(replayed.stopped, None);
    assert_eq!(
        replayed.replay,
        Some(ReplayRecord {
            review_digest: full.digest(),
            template_bundle_digest: full.template_bundle_digest.clone(),
            prompt_bundle_id: full.prompt_bundle_id.clone(),
            kinds: replay.kinds.clone(),
        })
    );
    let text = serde_json::to_string(&replayed).unwrap();
    assert_eq!(
        serde_json::from_str::<EngineeringReview>(&text).unwrap(),
        replayed
    );

    // A replay interrupted after its first question resumes past the
    // question it skips.
    let first = checkpoints.into_inner().unwrap().remove(0);
    assert_eq!(first.questions.len(), 1);
    let Run {
        review: resumed,
        bodies,
        ..
    } = replayed_run(
        &fixture,
        &routes,
        Box::new(reviewer),
        &replay,
        Some(&first),
        None,
    )
    .unwrap();
    assert_eq!(asked(&resumed), expected);
    assert_eq!(resumed.questions[0], first.questions[0]);
    assert_eq!(bodies.len(), 4);
    let other = Replay {
        review: &full,
        kinds: vec![QuestionKind::HotspotAssessment],
    };
    let refused = replayed_run(
        &fixture,
        &routes,
        Box::new(reviewer),
        &other,
        Some(&first),
        None,
    )
    .err()
    .unwrap();
    assert!(refused.contains("different replay"), "{refused}");
}

#[test]
fn a_replay_refuses_the_closing_questions_and_another_review() {
    let fixture = Fixture::scan(PYTHON_APP);
    let routes = routes(&[("fake", ProviderProtocol::Messages)], 32, 8);
    let full = run(&fixture, &routes, Box::new(reviewer), None).review;
    let refused = |review: &EngineeringReview, kinds: Vec<QuestionKind>, routes| {
        let replay = Replay { review, kinds };
        replayed_run(&fixture, routes, Box::new(reviewer), &replay, None, None)
            .err()
            .unwrap()
    };
    let hotspots = || vec![QuestionKind::HotspotAssessment];

    let error = refused(&full, vec![QuestionKind::RemediationPlan], &routes);
    assert!(error.contains("built from earlier answers"), "{error}");
    let error = refused(&full, Vec::new(), &routes);
    assert!(error.contains("at least one kind"), "{error}");
    let other = routes_with_budget(9);
    let error = refused(&full, hotspots(), &other);
    assert!(error.contains("different routes"), "{error}");
    let mut moved = full.clone();
    moved.questions[0].subject_ids.reverse();
    let error = refused(&moved, hotspots(), &routes);
    assert!(
        error.contains("other Hotspot assessment questions"),
        "{error}"
    );
}

fn routes_with_budget(per_question: usize) -> auditor_review::ReviewRoutesV2 {
    routes(&[("fake", ProviderProtocol::Messages)], 32, per_question)
}
