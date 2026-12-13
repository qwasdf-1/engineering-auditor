//! The review driver: asks each question in turn over the review's route,
//! answers the reviewer's retrieval calls, holds each answer to its
//! question, checks proposed patches, and records the whole review.
//!
//! Each question is one conversation that opens with the orientation pack,
//! the operator's brief, and the question (the plan also gets the earlier
//! answers). Retrieval and its budget are shared by the whole review, so
//! evidence one question read stays citable in the next. Every conversation
//! shares the opening as its prompt cache scope, and a read repeated within
//! a question is pointed at its earlier result instead of run again. What
//! the reviewer sees names hash IDs by short aliases ([`aliases`]),
//! expanded back before anything is checked or recorded.
//!
//! A review that stopped (every route target failed, or the run was
//! interrupted after a checkpoint) can be resumed: the questions answered
//! before the stop are kept, with the calls, spend, retrieval, aliases,
//! and patch checks, and the rest are asked again.
//!
//! A replay ([`replay`]) asks only some questions of a finished review
//! again, with the budget shares a full run gives them.

mod adopt;
mod agent;
mod aliases;
mod answer;
mod answer_tool;
mod calls;
mod checks;
mod conversation;
mod direct;
mod import_facts;
mod progress;
mod record;
mod replay;
mod revision;
mod route;
mod session;

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use super::document::{BoundedDocument, Item, Section};
use super::orientation::OrientationPack;
use super::questions::QuestionKind;
use super::retrieval::{RetrievalBudget, RetrievalHost};
use super::view::RepositoryView;
use crate::{
    HostedConsent, Question, QuestionAnswer, QuestionTemplateBundle, ReviewBrief,
    ReviewPromptBundleV2,
};

pub use agent::{
    AgentBudget, AgentEvents, AgentLaunch, AgentProvider, AgentRoute, AgentRuntime,
    AgentRuntimeKind, AgentSession, ClaudeCodeRuntime, OpencodeRuntime, VibeRuntime,
    AGENT_ROUTE_SCHEMA_VERSION, VIBE_LOGIN,
};
use aliases::Aliases;
use answer::wire_name as name;
pub(super) use answer::{earlier_answers, wire_name};
pub(crate) use calls::REVIEWER_TURN;
use checks::PatchChecks;
pub use record::{
    canonical_digest, CheckRequester, EngineeringReview, PatchCheckRecord, ProjectionSummary,
    QuestionRecord, QuestionStatus, ReviewCall, Spend, ENGINEERING_REVIEW_SCHEMA_VERSION,
};
pub use replay::{Replay, ReplayRecord};
pub use route::ReviewRoute;
use route::Route;
use session::QuestionSession;

/// Patches one review may check by default; each check is a scan.
pub const DEFAULT_PATCH_CHECKS: usize = 8;
const BRIEF_BYTES: usize = 8 * 1024;

/// Applies a patch to a scratch copy of the repository and re-scans it
/// (`auditor_scan::PatchChecker`). The verdict is the checker's record,
/// with at least a `verdict` field.
pub trait RecommendationChecker {
    fn check(&self, patch: &str, cited_findings: &[String]) -> Value;
}

pub struct ReviewSetup<'a> {
    /// The tree the repository map was verified against.
    pub repo_root: &'a Path,
    pub brief: Option<&'a ReviewBrief>,
    pub templates: &'a QuestionTemplateBundle,
    pub prompts: &'a ReviewPromptBundleV2,
    pub route: ReviewRoute<'a>,
    pub consent: HostedConsent,
    /// Offers `check_patch` and checks accepted patches when present.
    pub checker: Option<&'a dyn RecommendationChecker>,
    pub max_patch_checks: usize,
    /// A stopped review of the same inputs and configuration to continue.
    pub resume: Option<&'a EngineeringReview>,
    /// A finished review to ask some questions of again, and no others.
    pub replay: Option<&'a Replay<'a>>,
    /// Gets the review so far after each question, marked stopped, so an
    /// interrupted run leaves a record it can be resumed from.
    pub checkpoint: Option<&'a dyn Fn(&EngineeringReview)>,
    /// Gets a line as each question starts and ends, before each retry,
    /// and after each slow request, so a log shows a run's progress.
    pub progress: Option<&'a dyn Fn(&str)>,
}

impl Header {
    /// A fresh run's header: its inputs' digests and the pack it showed.
    fn new(view: &RepositoryView<'_>, setup: &ReviewSetup<'_>, pack: &OrientationPack) -> Self {
        Self {
            source_digest: view.source_digest.clone(),
            template_bundle_digest: setup.templates.digest().as_str().to_string(),
            prompt_bundle_id: setup.prompts.bundle_id.clone(),
            routes_digest: setup.route.digest(),
            brief_digest: setup.brief.map(canonical_digest),
            orientation: ProjectionSummary {
                markdown_digest: pack.audit.markdown_digest.clone(),
                markdown_bytes: pack.audit.markdown_bytes,
                evidence_ids: pack.evidence_ids.len(),
                truncated: pack.truncated,
            },
            resumed: 0,
            replay: setup.replay.map(Replay::record),
        }
    }
}

/// What every question opens with: the pack, then the brief if any.
fn opening(
    pack: &str,
    brief: Option<&ReviewBrief>,
    view: &RepositoryView<'_>,
) -> Result<String, String> {
    Ok(match brief {
        Some(brief) => format!("{pack}\n{}", brief_markdown(brief, &view.source_digest)?),
        None => pack.to_string(),
    })
}

/// Runs the review. Setup problems (consent, routes, a pack or question
/// that cannot be built) are errors; a provider that fails or a budget
/// that runs out leaves questions unanswered, with the reason recorded.
pub fn run_engineering_review(
    view: &RepositoryView<'_>,
    setup: ReviewSetup<'_>,
) -> Result<EngineeringReview, String> {
    let mut caller = Route::new(&setup)?;
    let pack = view.orientation_pack(setup.brief)?;
    let mut questions = Questions::new(view, setup.templates, setup.replay)?;
    let mut host = RetrievalHost::new(
        view,
        setup.repo_root,
        RetrievalBudget::default().tightened_by(setup.brief),
    )?;
    let opening = opening(&pack.markdown, setup.brief, view)?;
    let mut review = Review::new(&setup, &opening, &pack);
    let header = Header::new(view, &setup, &pack);
    if let Some(replay) = setup.replay {
        replay.check(&header, setup.max_patch_checks, &questions.list)?;
    }
    let (header, kept) = match setup.resume {
        Some(prior) => {
            let kept = review.resume(prior, &header, &mut questions, &mut caller, &mut host)?;
            let resumed = prior.resumed + 1;
            (Header { resumed, ..header }, kept)
        }
        None => (header, 0),
    };
    let mut next = kept;
    while let Some(asked) = questions.next_asked(next, &review.answers)? {
        next = asked + 1;
        let question = &questions.list[asked];
        let total = questions.list.len();
        caller.progress().question_started(
            (asked + 1, total),
            question.kind,
            review.stopped.is_some(),
        );
        host.start_question(questions.left(asked));
        caller.hold_for_closing(questions.closing_after(asked));
        review.ask(question, &mut caller, &mut host);
        if let Some(checkpoint) = setup.checkpoint.filter(|_| asked + 1 < total) {
            checkpoint(&review.checkpoint(&header, &caller, &host, (asked + 1, total)));
        }
    }
    let stopped = review.stopped.clone();
    Ok(review.record(&header, &caller, &host, stopped))
}

/// The review's questions: the ones the inputs decide, then, once their
/// answers are in, the closing ones those answers decide (the defect
/// search and the plan).
struct Questions<'v, 't> {
    view: &'v RepositoryView<'v>,
    templates: &'t QuestionTemplateBundle,
    list: Vec<Question>,
    rebuilt: bool,
    /// In a replay, the questions it asks; the rest keep their places, so
    /// budget shares are a full run's.
    replay: Option<&'t Replay<'t>>,
}

impl<'v, 't> Questions<'v, 't> {
    fn new(
        view: &'v RepositoryView<'v>,
        templates: &'t QuestionTemplateBundle,
        replay: Option<&'t Replay<'t>>,
    ) -> Result<Self, String> {
        Ok(Self {
            view,
            templates,
            list: view.questions(templates, &[])?,
            rebuilt: false,
            replay,
        })
    }

    /// The place of the next question the review asks from `index` on (a
    /// replay passes over the rest), reaching each place on the way.
    fn next_asked(
        &mut self,
        mut index: usize,
        answers: &[(QuestionKind, QuestionAnswer)],
    ) -> Result<Option<usize>, String> {
        loop {
            self.reach(index, answers)?;
            match self.list.get(index) {
                None => return Ok(None),
                Some(question) if self.replay.is_none_or(|replay| replay.asks(question)) => {
                    return Ok(Some(index))
                }
                Some(_) => index += 1,
            }
        }
    }

    /// Before asking question `index`: at the first closing question,
    /// rebuilds the list from the answers so far.
    fn reach(
        &mut self,
        index: usize,
        answers: &[(QuestionKind, QuestionAnswer)],
    ) -> Result<(), String> {
        let closing = self
            .list
            .iter()
            .position(|question| question.kind.is_closing())
            .unwrap_or(self.list.len());
        if !self.rebuilt && index >= closing {
            let answers = answers
                .iter()
                .map(|(_, answer)| answer.clone())
                .collect::<Vec<_>>();
            self.list = self.view.questions(self.templates, &answers)?;
            self.rebuilt = true;
        }
        Ok(())
    }

    /// Questions left from `index` on, counting a defect search the
    /// rebuild may add, so the retrieval budget keeps a share for it.
    fn left(&self, index: usize) -> usize {
        self.list.len() - index + usize::from(!self.rebuilt)
    }

    /// Closing questions after question `index`, counting a defect search
    /// the rebuild may add, so the request budget holds their share.
    fn closing_after(&self, index: usize) -> usize {
        let listed = self.list[index + 1..]
            .iter()
            .filter(|question| question.kind.is_closing())
            .count();
        listed + usize::from(!self.rebuilt)
    }
}

/// What a review record says about its inputs and configuration.
struct Header {
    source_digest: String,
    template_bundle_digest: String,
    prompt_bundle_id: crate::StableId,
    routes_digest: String,
    brief_digest: Option<String>,
    orientation: ProjectionSummary,
    resumed: u32,
    replay: Option<ReplayRecord>,
}

/// What the review's questions share: what they open with, the evidence
/// shown and the answers accepted so far, the patch checks, and the
/// aliases.
struct Review<'a> {
    system: String,
    /// The pack and brief every question opens with.
    cache_scope: String,
    /// Every evidence ID shown so far, by the pack, a question, or a tool.
    known: BTreeSet<String>,
    answers: Vec<(QuestionKind, QuestionAnswer)>,
    records: Vec<QuestionRecord>,
    checks: PatchChecks<'a>,
    stopped: Option<String>,
    aliases: Aliases,
    /// Whether the brief names a test command, so a defect claim may carry
    /// a reproducing test.
    reproduces: bool,
}

/// How a question's session ended.
enum Ending {
    Answered(Box<QuestionAnswer>, crate::RouteTarget),
    Unanswered(String),
}

impl<'a> Review<'a> {
    /// A review that has asked nothing yet.
    fn new(setup: &ReviewSetup<'a>, opening: &str, pack: &OrientationPack) -> Self {
        Self {
            cache_scope: opening.to_string(),
            system: format!(
                "{}\n\n{}",
                setup.prompts.core_instruction, setup.prompts.reviewer_instruction
            ),
            known: pack.evidence_ids.clone(),
            answers: Vec::new(),
            records: Vec::new(),
            checks: PatchChecks::new(setup.checker, setup.max_patch_checks),
            stopped: None,
            aliases: Aliases::default(),
            reproduces: setup
                .brief
                .is_some_and(|brief| brief.test_command.is_some()),
        }
    }
}

impl Review<'_> {
    /// The review record so far.
    fn record(
        &self,
        header: &Header,
        caller: &Route<'_>,
        host: &RetrievalHost<'_, '_>,
        stopped: Option<String>,
    ) -> EngineeringReview {
        let mut spend = caller.spend();
        spend.patch_checks = self.checks.spent();
        EngineeringReview {
            schema_version: ENGINEERING_REVIEW_SCHEMA_VERSION,
            source_digest: header.source_digest.clone(),
            template_bundle_digest: header.template_bundle_digest.clone(),
            prompt_bundle_id: header.prompt_bundle_id.clone(),
            routes_digest: header.routes_digest.clone(),
            brief_digest: header.brief_digest.clone(),
            max_patch_checks: self.checks.limit(),
            orientation: header.orientation.clone(),
            questions: self.records.clone(),
            patch_checks: self.checks.records().to_vec(),
            retrieval: host.log().to_vec(),
            calls: caller.calls().to_vec(),
            spend,
            stopped,
            resumed: header.resumed,
            replay: header.replay.clone(),
            id_aliases: self.aliases.table().clone(),
        }
    }

    /// The record after question `asked` of `total`, marked stopped so the
    /// run can resume from it if it ends there.
    fn checkpoint(
        &self,
        header: &Header,
        caller: &Route<'_>,
        host: &RetrievalHost<'_, '_>,
        (asked, total): (usize, usize),
    ) -> EngineeringReview {
        let stopped = self.stopped.clone().unwrap_or_else(|| {
            format!("the run was interrupted after question {asked} of {total}")
        });
        self.record(header, caller, host, Some(stopped))
    }

    /// Takes over a stopped review: keeps its questions up to the one it
    /// stopped on (all of them if it was interrupted between questions)
    /// and the state they left; the place of the first question not kept.
    fn resume(
        &mut self,
        prior: &EngineeringReview,
        header: &Header,
        questions: &mut Questions<'_, '_>,
        caller: &mut Route<'_>,
        host: &mut RetrievalHost<'_, '_>,
    ) -> Result<usize, String> {
        let Some(stopped) = &prior.stopped else {
            return Err("the review to resume finished; only a stopped review resumes".to_string());
        };
        let same = [
            (
                "schema version",
                prior.schema_version == ENGINEERING_REVIEW_SCHEMA_VERSION,
            ),
            ("source digest", prior.source_digest == header.source_digest),
            (
                "question templates",
                prior.template_bundle_digest == header.template_bundle_digest,
            ),
            (
                "prompt bundle",
                prior.prompt_bundle_id == header.prompt_bundle_id,
            ),
            ("routes", prior.routes_digest == header.routes_digest),
            ("brief", prior.brief_digest == header.brief_digest),
            (
                "patch-check limit",
                prior.max_patch_checks == self.checks.limit(),
            ),
            ("replay", prior.replay == header.replay),
        ];
        if let Some((what, _)) = same.iter().find(|(_, same)| !same) {
            return Err(format!(
                "the review to resume ran with a different {what}; resume only with the inputs and configuration it ran with"
            ));
        }
        let kept = prior
            .questions
            .iter()
            .take_while(|record| record.reason.as_ref() != Some(stopped))
            .collect::<Vec<_>>();
        // A replay's record holds only the questions it asks.
        let mut place = 0;
        for record in &kept {
            let Some(index) = questions.next_asked(place, &self.answers)? else {
                return Err(
                    "the review to resume asked more questions than this review has".to_string(),
                );
            };
            place = index + 1;
            let question = &questions.list[index];
            if record.question_id != question.question_id {
                return Err(format!(
                    "the review to resume asked {} where this review asks {}",
                    record.question_id, question.question_id
                ));
            }
            self.known.extend(question.evidence_ids.iter().cloned());
            let depended = self
                .answers
                .iter()
                .filter(|(_, answer)| question.depends_on.contains(&answer.question_id))
                .map(|(_, answer)| answer)
                .collect::<Vec<_>>();
            if let Some(source) = host.cited_source(question, &depended)? {
                self.known.extend(source.evidence_ids);
            }
            if let Some(answer) = &record.answer {
                self.answers.push((question.kind, answer.clone()));
            }
            self.records.push((*record).clone());
        }
        self.aliases = Aliases::restore(&prior.id_aliases)?;
        self.checks.resume(prior);
        host.resume(&prior.retrieval);
        self.known
            .extend(host.issued_evidence_ids().iter().cloned());
        caller.resume(prior);
        Ok(place)
    }

    fn ask(
        &mut self,
        question: &Question,
        caller: &mut Route<'_>,
        host: &mut RetrievalHost<'_, '_>,
    ) {
        let stopped = self.stopped.clone();
        let mut session = QuestionSession::open(self, host, question);
        session.conversation.spent = caller.question_spend(&question.question_id);
        let ending = match (&stopped, session.unbuilt()) {
            (Some(reason), _) => Ending::Unanswered(reason.clone()),
            (None, Some(reason)) => Ending::Unanswered(reason),
            (None, None) => caller.converse(&mut session),
        };
        let mut record = session.close().record();
        match ending {
            Ending::Answered(answer, target) => {
                self.checks.accepted(question, &answer);
                record.status = QuestionStatus::Answered;
                record.target = Some(target);
                record.answer = Some((*answer).clone());
                self.answers.push((question.kind, *answer));
            }
            Ending::Unanswered(reason) => record.reason = Some(reason),
        }
        if stopped.is_none() {
            caller.progress().question_ended(&record);
        }
        self.records.push(record);
    }
}

/// The operator's goals, constraints, and risk posture, shown after the
/// pack.
fn brief_markdown(brief: &ReviewBrief, source_digest: &str) -> Result<String, String> {
    let mut items = vec![Item::notes(
        "Goals",
        brief
            .goals
            .iter()
            .map(|goal| format!("{} ({})", goal.text, name(&goal.priority)))
            .collect(),
    )];
    if !brief.constraints.is_empty() {
        items.push(Item::notes(
            "Constraints",
            brief
                .constraints
                .iter()
                .map(|constraint| format!("{}: {}", name(&constraint.kind), constraint.text))
                .collect(),
        ));
    }
    let posture = &brief.risk_posture;
    items.push(Item::text(
        "Risk posture",
        format!(
            "change tolerance {}, operational criticality {}, security sensitivity {}",
            name(&posture.change_tolerance),
            name(&posture.operational_criticality),
            name(&posture.security_sensitivity)
        ),
    ));
    if !brief.excluded_domains.is_empty() {
        items.push(Item::notes("Out of scope", brief.excluded_domains.clone()));
    }
    BoundedDocument::new("Operator brief", vec![Section::new("Brief", items)])
        .render(BRIEF_BYTES, source_digest)
        .map(|rendered| rendered.markdown)
}
