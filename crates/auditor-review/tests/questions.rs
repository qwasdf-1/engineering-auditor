//! Question templates over real scans of the fixture repositories: what
//! each kind's trigger asks, and the answers the check accepts and refuses.

#[path = "reviewer/fixture.rs"]
mod fixture;

use std::collections::BTreeSet;

use auditor_review::{
    ClaimConfidence, ClaimDraft, ClaimSlot, ClaimStatus, ContextualRecommendation,
    DetectorAdviceRelationship, Disposition, EngineeringClaim, EngineeringClaimKind,
    HotspotVerdict, Materiality, Question, QuestionAnswer, QuestionKind, QuestionTemplateBundle,
    RecommendationDraft, RecommendationFamily, SetAside, SubjectVerdict, VerificationStep,
};
use fixture::{assert_cites_only_issued, Fixture, GO_SERVICE, PYTHON_APP};
use serde_json::Value;

fn questions(fixture: &Fixture) -> Vec<Question> {
    fixture
        .view()
        .questions(&QuestionTemplateBundle::checked_in().unwrap(), &[])
        .unwrap()
}

fn kinds(questions: &[Question]) -> Vec<QuestionKind> {
    questions.iter().map(|question| question.kind).collect()
}

fn claim(
    question: &Question,
    slot: ClaimSlot,
    kind: EngineeringClaimKind,
    cites: &[&str],
) -> EngineeringClaim {
    failing_claim(question, slot, kind, cites, None)
}

/// A claim with a failure scenario, which only a defect takes.
fn failing_claim(
    question: &Question,
    slot: ClaimSlot,
    kind: EngineeringClaimKind,
    cites: &[&str],
    failure_scenario: Option<&str>,
) -> EngineeringClaim {
    EngineeringClaim::from_draft(
        question.question_id.clone(),
        ClaimDraft {
            slot,
            kind,
            proposition: format!("{slot:?} as cited"),
            status: ClaimStatus::Substantiated,
            supporting_evidence_ids: cites.iter().map(|id| id.to_string()).collect(),
            counter_evidence_ids: Vec::new(),
            dependency_claim_ids: Vec::new(),
            assumptions: Vec::new(),
            confidence: ClaimConfidence::Medium,
            failure_scenario: failure_scenario.map(str::to_string),
            reproduction: None,
        },
    )
    .unwrap()
}

fn recommendation(
    question: &Question,
    family: RecommendationFamily,
    premises: &[&EngineeringClaim],
    findings: &[&str],
) -> ContextualRecommendation {
    ContextualRecommendation::from_draft(
        question.question_id.clone(),
        RecommendationDraft {
            family,
            summary: format!("{family:?} for {}", findings.join(", ")),
            scope_ids: findings.iter().map(|id| id.to_string()).collect(),
            premise_claim_ids: premises
                .iter()
                .map(|claim| claim.claim_id.clone())
                .collect(),
            affected_finding_ids: findings.iter().map(|id| id.to_string()).collect(),
            detector_advice_relationship: DetectorAdviceRelationship::Consolidates,
            preconditions: Vec::new(),
            expected_benefits: Vec::new(),
            risks: Vec::new(),
            costs: Vec::new(),
            alternatives: Vec::new(),
            no_alternative_reason: None,
            verification_steps: vec![VerificationStep {
                method: "scan again".to_string(),
                expected_observation: "the findings are gone".to_string(),
                evidence_ids: Vec::new(),
            }],
            materiality: Materiality::Medium,
            materiality_basis: "the cited findings".to_string(),
            confidence: ClaimConfidence::Medium,
            patch: None,
            adopted_recommendation_ids: Vec::new(),
            resolved_defect_ids: Vec::new(),
        },
    )
    .unwrap()
}

fn answer(
    question: &Question,
    claims: Vec<EngineeringClaim>,
    recommendations: Vec<ContextualRecommendation>,
    ranking: Vec<String>,
) -> QuestionAnswer {
    QuestionAnswer {
        question_id: question.question_id.clone(),
        claims,
        recommendations,
        ranking,
        verdicts: Vec::new(),
        set_aside: Vec::new(),
    }
}

/// A source span the python fixture's reviewer is taken to have read.
const READ_SPAN: &str = "source-span:app/store/db.py#L8-L12";

fn hotspot_answer(question: &Question, first: HotspotVerdict) -> QuestionAnswer {
    let risks = question
        .subjects
        .iter()
        .map(|subject| {
            claim(
                question,
                ClaimSlot::HotspotRisk,
                EngineeringClaimKind::RecommendationPremise,
                &[&subject.id],
            )
        })
        .collect::<Vec<_>>();
    let mut answer = answer(question, risks, Vec::new(), Vec::new());
    answer.verdicts = question
        .subjects
        .iter()
        .enumerate()
        .map(|(index, subject)| SubjectVerdict {
            subject: subject.id.clone(),
            verdict: if index == 0 {
                first
            } else {
                HotspotVerdict::Low
            },
        })
        .collect();
    answer
}

const SCENARIO: &str = "A store opened twice leaks the first handle.";

fn defect(question: &Question, cites: &str, scenario: &str) -> EngineeringClaim {
    failing_claim(
        question,
        ClaimSlot::UnreportedDefect,
        EngineeringClaimKind::Actionability,
        &[cites],
        Some(scenario),
    )
}

/// The python fixture's questions and well-formed answers to them, in
/// order: two hotspot batches, the shared cause, and the architecture,
/// then the defect search and the plan those answers lead to.
struct Answered {
    asked: Vec<Question>,
    answers: Vec<QuestionAnswer>,
    known: BTreeSet<String>,
}

fn python_answers(python: &Fixture) -> Answered {
    let mut known = known(python);
    known.insert(READ_SPAN.to_string());
    let first = questions(python);
    let [hotspots, more_hotspots, cluster, architecture, _] = &first[..] else {
        panic!("the python fixture first asks five questions");
    };
    let findings = cluster
        .finding_ids
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let cause = claim(
        cluster,
        ClaimSlot::CausalOverlap,
        EngineeringClaimKind::RootCause,
        &findings,
    );
    let fix = recommendation(
        cluster,
        RecommendationFamily::SharedRootRemediation,
        &[&cause],
        &findings,
    );
    let structure = architecture
        .subjects
        .iter()
        .map(|subject| subject.id.as_str())
        .collect::<Vec<_>>();
    let intended = claim(
        architecture,
        ClaimSlot::IntendedStructure,
        EngineeringClaimKind::RecommendationPremise,
        &structure,
    );
    let mut answers = vec![
        hotspot_answer(hotspots, HotspotVerdict::High),
        hotspot_answer(more_hotspots, HotspotVerdict::Low),
        answer(cluster, vec![cause.clone()], vec![fix.clone()], Vec::new()),
        answer(architecture, vec![intended], Vec::new(), Vec::new()),
    ];
    let asked = python
        .view()
        .questions(&QuestionTemplateBundle::checked_in().unwrap(), &answers)
        .unwrap();
    let [.., defects, plan] = &asked[..] else {
        unreachable!()
    };
    let found = defect(defects, READ_SPAN, SCENARIO);
    // One step carries out the shared fix; another fixes the defect.
    let mut adopting = fix.to_draft();
    adopting.adopted_recommendation_ids = vec![fix.recommendation_id.clone()];
    let adopting =
        ContextualRecommendation::from_draft(plan.question_id.clone(), adopting).unwrap();
    let mut fixing = recommendation(
        plan,
        RecommendationFamily::SharedRootRemediation,
        &[&found],
        &[READ_SPAN],
    )
    .to_draft();
    fixing.summary = "Close the first handle before opening another.".to_string();
    fixing.affected_finding_ids.clear();
    fixing.resolved_defect_ids = vec![found.claim_id.clone()];
    let fixing = ContextualRecommendation::from_draft(plan.question_id.clone(), fixing).unwrap();
    let ranking = [&adopting, &fixing]
        .map(|step| step.recommendation_id.as_str().to_string())
        .to_vec();
    answers.push(answer(defects, vec![found], Vec::new(), Vec::new()));
    answers.push(answer(plan, Vec::new(), vec![adopting, fixing], ranking));
    Answered {
        asked,
        answers,
        known,
    }
}

fn known(fixture: &Fixture) -> BTreeSet<String> {
    fixture.view().orientation_pack(None).unwrap().evidence_ids
}

#[test]
fn each_fixture_asks_what_its_scan_supports_with_the_plan_last() {
    let python = Fixture::scan(PYTHON_APP);
    let asked = questions(&python);
    assert_eq!(
        kinds(&asked),
        [
            QuestionKind::HotspotAssessment,
            QuestionKind::HotspotAssessment,
            QuestionKind::SharedRootCause,
            QuestionKind::ArchitectureReview,
            QuestionKind::RemediationPlan
        ]
    );
    for question in &asked {
        assert_cites_only_issued(&question.markdown, &question.evidence_ids);
        assert!(question.markdown.contains(question.question_id.as_str()));
        assert!(question
            .question_id
            .as_str()
            .starts_with("engineering-case:"));
    }
    // The hotspots come in batches.
    assert_eq!((asked[0].subjects.len(), asked[1].subjects.len()), (3, 2));
    let plan = &asked[4];
    assert_eq!(
        plan.depends_on,
        asked[..4]
            .iter()
            .map(|question| question.question_id.clone())
            .collect::<Vec<_>>()
    );
    assert!(plan.subjects.is_empty());
    assert_eq!(
        plan.finding_ids.len(),
        python.report["findings"].as_array().unwrap().len()
    );

    let cluster = &asked[2];
    assert_eq!(cluster.subjects.len(), 1);
    assert_eq!(
        cluster.subjects[0].id,
        python.symbol_id("record", "function")
    );
    assert_eq!(cluster.finding_ids.len(), 2);

    let architecture = &asked[3];
    assert_eq!(architecture.subjects[0].id, "module-cycle:1");
    assert!(architecture.subjects[1].id.starts_with("finding:"));
    assert_eq!(
        architecture.finding_ids,
        vec![architecture.subjects[1].id.clone()]
    );

    let ids = |questions: &[Question]| {
        questions
            .iter()
            .map(|question| question.question_id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&asked), ids(&questions(&python)));

    let go = Fixture::scan(GO_SERVICE);
    let asked = questions(&go);
    assert_eq!(
        kinds(&asked),
        [
            QuestionKind::HotspotAssessment,
            QuestionKind::SharedRootCause,
            QuestionKind::RemediationPlan
        ],
        "no module cycle or structure finding, so no architecture question"
    );
    assert_eq!(asked[2].depends_on.len(), 2);
}

#[test]
fn the_answers_decide_the_defect_search_and_the_plan() {
    let python = Fixture::scan(PYTHON_APP);
    let Answered { asked, answers, .. } = python_answers(&python);
    let bundle = QuestionTemplateBundle::checked_in().unwrap();
    // The high-risk file and the shared cause's subject are searched; the
    // plan depends on every earlier question, the search included.
    let defects = &asked[4];
    assert_eq!(defects.kind, QuestionKind::UnreportedDefects);
    assert_eq!(
        defects
            .subjects
            .iter()
            .map(|subject| subject.id.as_str())
            .collect::<Vec<_>>(),
        [
            asked[0].subjects[0].id.as_str(),
            asked[2].subjects[0].id.as_str()
        ]
    );
    assert!(defects.subjects[0].summary.ends_with("(high risk)"));
    assert!(defects.subjects[1].summary.ends_with("(shared root cause)"));
    assert!(defects.recommendation_families.is_empty());
    let plan = &asked[5];
    assert_eq!(plan.depends_on.len(), 5);
    assert_ne!(
        plan.question_id,
        questions(&python)[4].question_id,
        "whether a search was asked is part of the plan's identity"
    );

    // A medium verdict is searched too; low verdicts and a cause that does
    // not stand ask no search.
    let rebuilt = |answers: &[QuestionAnswer]| python.view().questions(&bundle, answers).unwrap();
    let mut medium = answers[..4].to_vec();
    medium[0].verdicts[0].verdict = HotspotVerdict::Medium;
    assert_eq!(rebuilt(&medium)[4].subjects.len(), 2);
    let mut quiet = answers[..4].to_vec();
    quiet[0].verdicts[0].verdict = HotspotVerdict::Low;
    quiet[2].claims[0].content.status = ClaimStatus::NotSubstantiated;
    assert_eq!(
        kinds(&rebuilt(&quiet))[4..],
        [QuestionKind::RemediationPlan]
    );
    // Before any answer, no search is asked.
    assert_eq!(kinds(&rebuilt(&[]))[4..], [QuestionKind::RemediationPlan]);
}

#[test]
fn well_formed_answers_pass_the_check() {
    let python = Fixture::scan(PYTHON_APP);
    let Answered {
        asked,
        answers,
        known,
    } = python_answers(&python);
    assert_eq!(asked.len(), answers.len());
    for (index, (question, answer)) in asked.iter().zip(&answers).enumerate() {
        question
            .check_answer(answer, &known, &answers[..index])
            .unwrap_or_else(|error| panic!("{:?}: {error}", question.kind));
    }
    // A search that finds nothing answers with no claims.
    let mut none = answers[4].clone();
    none.claims.clear();
    asked[4].check_answer(&none, &known, &answers[..4]).unwrap();
}

#[test]
fn answers_that_break_their_kind_are_refused() {
    let python = Fixture::scan(PYTHON_APP);
    let Answered {
        asked,
        answers,
        known,
    } = python_answers(&python);
    let refused = |index: usize, answer: &QuestionAnswer, earlier: &[QuestionAnswer]| {
        asked[index]
            .check_answer(answer, &known, earlier)
            .expect_err("the check refuses the answer")
    };

    let mut hotspots = answers[0].clone();
    hotspots.claims.pop();
    assert!(refused(0, &hotspots, &[]).contains("no claim cites subject"));
    let mut hotspots = answers[0].clone();
    hotspots.verdicts.pop();
    assert!(refused(0, &hotspots, &[]).contains("verdicts must judge every subject once"));
    let mut hotspots = answers[0].clone();
    hotspots.verdicts.push(hotspots.verdicts[0].clone());
    assert!(refused(0, &hotspots, &[]).contains("judged twice"));
    let mut hotspots = answers[0].clone();
    hotspots.ranking = vec![asked[0].subjects[0].id.clone()];
    assert!(refused(0, &hotspots, &[]).contains("takes no ranking"));
    let mut hotspots = answers[0].clone();
    hotspots.question_id = answers[1].question_id.clone();
    assert!(refused(0, &hotspots, &[]).contains("the answer is for"));
    let mut hotspots = answers[0].clone();
    hotspots.claims[0] = claim(
        &asked[0],
        ClaimSlot::HotspotRisk,
        EngineeringClaimKind::RecommendationPremise,
        &["file:not-issued"],
    );
    assert!(refused(0, &hotspots, &[]).contains("cites unknown evidence"));
    for (span, inside) in [
        ("#L8-L12", true),
        ("#L9-L10", true),
        ("#L7-L10", false),
        ("#L10-L13", false),
        ("#L10-L9", false),
    ] {
        let mut narrowed = answers[0].clone();
        narrowed.claims[0] = claim(
            &asked[0],
            ClaimSlot::HotspotRisk,
            EngineeringClaimKind::RecommendationPremise,
            &[
                &asked[0].subjects[0].id,
                &format!("source-span:app/store/db.py{span}"),
            ],
        );
        let checked = asked[0].check_answer(&narrowed, &known, &[]);
        assert_eq!(checked.is_ok(), inside, "{span}: {checked:?}");
    }

    let cluster = &asked[2];
    let lone = claim(
        cluster,
        ClaimSlot::CausalOverlap,
        EngineeringClaimKind::RootCause,
        &[&cluster.finding_ids[0]],
    );
    let lone_answer = answer(cluster, vec![lone], Vec::new(), Vec::new());
    assert!(refused(2, &lone_answer, &[]).contains("a shared cause explains at least two"));
    let mut two_fixes = answers[2].clone();
    let findings = cluster
        .finding_ids
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    two_fixes.recommendations.push(recommendation(
        cluster,
        RecommendationFamily::SharedRootRemediation,
        &[&answers[2].claims[0]],
        &findings[..1],
    ));
    assert!(refused(2, &two_fixes, &[]).contains("one shared cause gets one fix"));
    let mut ranked = answers[2].clone();
    ranked.ranking = vec![cluster.subjects[0].id.clone()];
    assert!(refused(2, &ranked, &[]).contains("takes no ranking"));
    let mut judged = answers[2].clone();
    judged.verdicts = answers[0].verdicts.clone();
    assert!(refused(2, &judged, &[]).contains("takes no verdicts"));
    let mut outside = answers[2].clone();
    outside.recommendations = vec![recommendation(
        cluster,
        RecommendationFamily::StructuralRefactor,
        &[&answers[2].claims[0]],
        &findings,
    )];
    assert!(refused(2, &outside, &[]).contains("family is outside"));
    let failing = failing_claim(
        cluster,
        ClaimSlot::CausalOverlap,
        EngineeringClaimKind::RootCause,
        &findings,
        Some("It fails."),
    );
    let scenario = answer(cluster, vec![failing], Vec::new(), Vec::new());
    assert!(refused(2, &scenario, &[]).contains("is not an unreported_defect"));

    let architecture = &asked[3];
    let violation = claim(
        architecture,
        ClaimSlot::StructuralViolation,
        EngineeringClaimKind::RecommendationPremise,
        &["module-cycle:1", &architecture.subjects[1].id],
    );
    let no_intent = answer(architecture, vec![violation], Vec::new(), Vec::new());
    assert!(refused(3, &no_intent, &[]).contains("no intended structure"));

    // A defect names how it fails and the lines that are wrong, and leaves
    // the fix to the plan.
    let defects = &asked[4];
    let mut silent = answers[4].clone();
    silent.claims[0] = defect(defects, READ_SPAN, " ");
    assert!(refused(4, &silent, &answers[..4]).contains("states no failure_scenario"));
    let mut unplaced = answers[4].clone();
    unplaced.claims[0] = defect(defects, &defects.subjects[0].id, SCENARIO);
    assert!(refused(4, &unplaced, &answers[..4]).contains("cites no source-span"));
    let mut fixed = answers[4].clone();
    fixed.recommendations = answers[2].recommendations.clone();
    assert!(refused(4, &fixed, &answers[..4]).contains("takes no recommendations"));

    let plan = &asked[5];
    let earlier = &answers[..5];
    let mut unranked = answers[5].clone();
    unranked.ranking.clear();
    assert!(refused(5, &unranked, earlier).contains("every recommendation ID"));
    assert!(
        refused(5, &answers[5], &[]).contains("dangling premise"),
        "the plan's premise is a cluster claim, so it needs the earlier answers"
    );
    let mut unsupported = earlier.to_vec();
    let premise = &answers[5].recommendations[0].premise_claim_ids[0];
    for claim in unsupported.iter_mut().flat_map(|answer| &mut answer.claims) {
        if claim.claim_id == *premise {
            claim.content.status = ClaimStatus::NotSubstantiated;
        }
    }
    let invalidated = refused(5, &answers[5], &unsupported);
    assert!(
        invalidated.contains(&format!("claim {premise} is not_substantiated")),
        "the reason names the premise and its status: {invalidated}"
    );
    let step = |edit: &dyn Fn(&mut RecommendationDraft)| {
        let mut draft = answers[5].recommendations[0].to_draft();
        edit(&mut draft);
        let step = ContextualRecommendation::from_draft(plan.question_id.clone(), draft).unwrap();
        let mut edited = answers[5].clone();
        edited.ranking[0] = step.recommendation_id.as_str().to_string();
        edited.recommendations[0] = step;
        edited
    };
    let unfounded = step(&|draft| draft.affected_finding_ids.clear());
    assert!(refused(5, &unfounded, earlier).contains("resolves nothing"));
    let mut no_steps = answers[5].clone();
    no_steps.recommendations.clear();
    no_steps.ranking.clear();
    assert!(refused(5, &no_steps, earlier).contains("the plan has no steps"));

    // Every earlier recommendation is placed exactly once, by a step's
    // adoption or in set_aside with a reason.
    let fix = answers[2].recommendations[0].recommendation_id.clone();
    let dropped = step(&|draft| draft.adopted_recommendation_ids.clear());
    assert!(refused(5, &dropped, earlier).contains("are not placed"));
    let mut set_aside = dropped.clone();
    set_aside.set_aside = vec![SetAside {
        recommendation_id: fix.clone(),
        disposition: Disposition::Deferred,
        reason: "The defect comes first.".to_string(),
    }];
    plan.check_answer(&set_aside, &known, earlier).unwrap();
    let mut twice = answers[5].clone();
    twice.set_aside = set_aside.set_aside.clone();
    assert!(refused(5, &twice, earlier).contains("placed more than once"));
    let mut unexplained = set_aside.clone();
    unexplained.set_aside[0].reason.clear();
    assert!(refused(5, &unexplained, earlier).contains("set_aside gives no reason"));
    let mut foreign = set_aside.clone();
    foreign.set_aside[0].recommendation_id = premise.clone();
    assert!(refused(5, &foreign, earlier)
        .contains("which is not a recommendation of an earlier answer"));

    // A defect step fixes an earlier defect claim, with no patch.
    let mut patched = answers[5].clone();
    let mut draft = patched.recommendations[1].to_draft();
    draft.patch = Some("--- a/app/store/db.py\n+++ b/app/store/db.py\n".to_string());
    patched.recommendations[1] =
        ContextualRecommendation::from_draft(plan.question_id.clone(), draft).unwrap();
    patched.ranking[1] = patched.recommendations[1]
        .recommendation_id
        .as_str()
        .to_string();
    assert!(refused(5, &patched, earlier).contains("carries no patch"));
    let unknown_defect = step(&|draft| draft.resolved_defect_ids = vec![premise.clone()]);
    assert!(refused(5, &unknown_defect, earlier).contains("is not an unreported_defect claim"));

    let lifecycle = |reason: Option<&str>| {
        let moved = step(&|draft| {
            draft.family = RecommendationFamily::LifecycleReownership;
            draft.no_alternative_reason = reason.map(str::to_string);
        });
        plan.check_answer(&moved, &known, earlier)
    };
    assert!(lifecycle(None)
        .unwrap_err()
        .contains("lifecycle_reownership, which requires an alternative: add one or more entries to its alternatives"));
    lifecycle(Some("the wider owner is the only one")).unwrap();
}

fn edited_bundle(edit: impl FnOnce(&mut Value)) -> Result<QuestionTemplateBundle, String> {
    let mut value = serde_json::to_value(QuestionTemplateBundle::checked_in().unwrap()).unwrap();
    edit(&mut value);
    QuestionTemplateBundle::from_json(&value.to_string())
}

#[test]
fn the_template_bundle_is_checked_and_its_limits_apply() {
    assert!(edited_bundle(|bundle| {
        bundle["templates"].as_array_mut().unwrap().swap(0, 3);
    })
    .unwrap_err()
    .contains("in that order"));
    assert!(edited_bundle(|bundle| bundle["templates"][4]["max_subjects"] = 2.into()).is_err());
    // The defect search is asked once and recommends nothing.
    assert!(edited_bundle(|bundle| bundle["templates"][3]["max_questions"] = 2.into()).is_err());
    assert!(edited_bundle(|bundle| {
        bundle["templates"][3]["recommendation_families"] =
            serde_json::json!(["narrowed_remediation"]);
    })
    .is_err());
    assert!(edited_bundle(|bundle| bundle["templates"][0]["max_subjects"] = 0.into()).is_err());
    assert!(edited_bundle(|bundle| {
        bundle["templates"][1]["claim_slots"] =
            serde_json::json!(["responsibility", "responsibility"]);
    })
    .is_err());
    assert!(edited_bundle(|bundle| bundle["templates"][0]["extra"] = 1.into()).is_err());

    let narrow = edited_bundle(|bundle| {
        bundle["templates"][0]["max_subjects"] = 2.into();
        bundle["templates"][2]["max_subjects"] = 1.into();
        bundle["templates"][1]["question"] = "Retuned wording.".into();
    })
    .unwrap();
    let python = Fixture::scan(PYTHON_APP);
    let asked = python.view().questions(&narrow, &[]).unwrap();
    let of = |questions: &[Question], kind| {
        questions
            .iter()
            .find(|question| question.kind == kind)
            .unwrap()
            .clone()
    };
    // Five files in batches of two make three hotspot questions.
    let batches = asked
        .iter()
        .filter(|question| question.kind == QuestionKind::HotspotAssessment)
        .map(|question| question.subjects.len())
        .collect::<Vec<_>>();
    assert_eq!(batches, [2, 2, 1]);
    let architecture = of(&asked, QuestionKind::ArchitectureReview);
    assert_eq!(architecture.subjects.len(), 1);
    assert!(architecture
        .markdown
        .contains("Subjects (1 more not asked about)"));
    let cluster = of(&asked, QuestionKind::SharedRootCause);
    assert!(cluster.markdown.contains("Retuned wording."));
    assert_ne!(
        cluster.question_id,
        of(&questions(&python), QuestionKind::SharedRootCause).question_id,
        "the template bundle is part of a question's identity"
    );
}

#[test]
fn one_prolific_structure_detector_does_not_crowd_out_the_rest() {
    let god_module: String = (0..21)
        .map(|index| format!("def step_{index}():\n    return {index}\n\n\n"))
        .collect();
    let mut files = PYTHON_APP.to_vec();
    files.extend([
        ("app/a_one.py", god_module.as_str()),
        ("app/a_two.py", god_module.as_str()),
    ]);
    let fixture = Fixture::scan(&files);
    let bundle = edited_bundle(|bundle| bundle["templates"][2]["max_subjects"] = 3.into()).unwrap();
    let asked = fixture.view().questions(&bundle, &[]).unwrap();
    let architecture = asked
        .iter()
        .find(|question| question.kind == QuestionKind::ArchitectureReview)
        .unwrap();
    let summaries = architecture
        .subjects
        .iter()
        .map(|subject| subject.summary.as_str())
        .collect::<Vec<_>>();
    assert!(
        summaries[0].contains("modules import each other"),
        "{summaries:?}"
    );
    assert!(
        summaries[1].contains("architectural_layering"),
        "{summaries:?}"
    );
    assert!(summaries[2].contains("god_module"), "{summaries:?}");
    assert!(architecture
        .markdown
        .contains("Subjects (1 more not asked about)"));
}
