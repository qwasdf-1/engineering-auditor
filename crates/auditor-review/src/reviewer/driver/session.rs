//! One question's session: the message it opens with, the tools it offers,
//! and the result of each tool call the reviewer makes, whichever route
//! carries the calls. Retrieval, the answer check, and patch checks run on
//! hash IDs; what the reviewer sees names them by alias.

use std::collections::BTreeSet;

use serde_json::Value;

use super::answer::{accept, accepted_markdown, earlier_answers, with_refs};
use super::answer_tool::{answer_tool, ANSWER_TOOL};
use super::checks::CHECK_TOOL;
use super::conversation::{repeated, tool_result, Conversation};
use super::revision::{addressable, draft_answer, held_summary};
use super::Review;
use crate::reviewer::questions::QuestionKind;
use crate::reviewer::retrieval::RetrievalHost;
use crate::{NativeConversationMessage, NativeToolCall, Question, QuestionAnswer};

pub(super) struct QuestionSession<'q, 'r, 'a, 'v, 'w> {
    pub(super) review: &'r mut Review<'a>,
    host: &'r mut RetrievalHost<'v, 'w>,
    pub(super) conversation: Conversation<'q>,
    /// Why the question's message could not be built, if it could not.
    unbuilt: Option<String>,
    accepted: Option<QuestionAnswer>,
}

impl<'q, 'r, 'a, 'v, 'w> QuestionSession<'q, 'r, 'a, 'v, 'w> {
    /// Opens the question: its evidence counts as shown, and its message
    /// and tools are built.
    pub(super) fn open(
        review: &'r mut Review<'a>,
        host: &'r mut RetrievalHost<'v, 'w>,
        question: &'q Question,
    ) -> Self {
        review.known.extend(question.evidence_ids.iter().cloned());
        let (user, unbuilt) = match question_message(review, host, question) {
            Ok(user) => (user, None),
            Err(error) => (
                format!("{}\n{}", review.cache_scope, question.markdown),
                Some(format!(
                    "the question's message could not be built: {error}"
                )),
            ),
        };
        let mut tools = host.tool_specs();
        tools.push(answer_tool(question, review.reproduces));
        tools.extend(review.checks.tool());
        let conversation = Conversation::new(question, review.aliases.shorten(&user), tools);
        Self {
            review,
            host,
            conversation,
            unbuilt,
            accepted: None,
        }
    }

    pub(super) fn close(self) -> Conversation<'q> {
        self.conversation
    }
}

impl QuestionSession<'_, '_, '_, '_, '_> {
    /// Why the question cannot be asked, if its message could not be built.
    pub(super) fn unbuilt(&mut self) -> Option<String> {
        self.unbuilt.take()
    }

    /// Starts the reviewer's next reply, with its own result allowance.
    pub(super) fn start_reply(&mut self) {
        self.host.start_reply();
    }

    /// The result of one tool call, as the reviewer sees it.
    pub(super) fn call(&mut self, call: &NativeToolCall) -> NativeConversationMessage {
        // The reviewer's call names aliases; the host runs it on IDs.
        let call = &NativeToolCall {
            arguments: self.review.aliases.expand(&call.arguments),
            ..call.clone()
        };
        let message = match (&self.accepted, call.name.as_str()) {
            (Some(_), _) => tool_result(
                call,
                "The question is already answered; this call was not run.".to_string(),
            ),
            (None, ANSWER_TOOL) => {
                let (answer, markdown) = self.answer_call(call);
                self.accepted = answer;
                tool_result(call, markdown)
            }
            (None, _) if self.conversation.answering => tool_result(
                call,
                format!("Reading is over for this question; this call was not run. Answer with {ANSWER_TOOL}."),
            ),
            (None, CHECK_TOOL) => tool_result(
                call,
                self.review
                    .checks
                    .reviewer_call(self.conversation.question, call),
            ),
            (None, _) if self.host.reply_spent() => self.host.deferred(call),
            (None, _) if self.conversation.repeats(call) => repeated(call),
            (None, _) => {
                let message = self.host.answer(call);
                self.review
                    .known
                    .extend(self.host.issued_evidence_ids().iter().cloned());
                message
            }
        };
        self.review.aliases.shown(message)
    }

    /// The accepted answer, once one was given.
    pub(super) fn take_answer(&mut self) -> Option<QuestionAnswer> {
        self.accepted.take()
    }

    /// Ends the question unanswered; `stops` ends the review too.
    pub(super) fn stop(&mut self, reason: &str, stops: bool) {
        if stops {
            self.review.stopped = Some(reason.to_string());
        }
    }

    /// The reviewer's `answer_question` call: the accepted answer, or the
    /// rejection recorded and the answer held for a revision; with the
    /// tool result either way.
    fn answer_call(&mut self, call: &NativeToolCall) -> (Option<QuestionAnswer>, String) {
        let draft = draft_answer(self.conversation.held.as_ref(), &call.arguments);
        let checked = match &call.validation_error {
            Some(error) => Err(format!("invalid arguments: {error}")),
            None => self.answer(&draft),
        };
        match checked {
            Ok((answer, markdown)) => (Some(answer), markdown),
            Err(reason) => {
                let source = self.unread_source(&draft);
                let draft = addressable(draft);
                let markdown = format!(
                    "# Answer rejected\n\n{reason}\n\n{source}{}\n",
                    held_summary(&draft)
                );
                self.conversation.rejected.push(reason);
                self.conversation.held = Some(draft);
                (None, markdown)
            }
        }
    }

    /// The source of the lines the draft's recommendations would change
    /// that nothing has shown yet, now counted as shown; empty when there
    /// are none.
    fn unread_source(&mut self, draft: &Value) -> String {
        let resolves = draft["recommendations"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|recommendation| recommendation["resolves"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        match self.host.unread_source(&resolves, &self.review.known) {
            Ok(Some(source)) => {
                self.review.known.extend(source.evidence_ids);
                format!("{}\n", source.markdown)
            }
            _ => String::new(),
        }
    }

    fn answer(&self, arguments: &Value) -> Result<(QuestionAnswer, String), String> {
        let earlier = self
            .review
            .answers
            .iter()
            .map(|(_, answer)| answer.clone())
            .collect::<Vec<_>>();
        let accepted = accept(
            self.conversation.question,
            arguments,
            self.host.view,
            &self.review.known,
            &earlier,
        )?;
        self.review
            .checks
            .refusal(&accepted.answer)
            .map_err(|error| with_refs(error, &accepted.claim_ids, &accepted.recommendation_ids))?;
        let markdown = accepted_markdown(&accepted);
        Ok((accepted.answer, markdown))
    }
}

/// The question's first message: the opening, the question, its findings'
/// source, and for the plan the answers it builds on. A document that
/// cannot be built leaves this question unanswered, not the review stopped.
fn question_message(
    review: &mut Review<'_>,
    host: &RetrievalHost<'_, '_>,
    question: &Question,
) -> Result<String, String> {
    let mut user = format!("{}\n{}", review.cache_scope, question.markdown);
    let mut shown = BTreeSet::new();
    let earlier = review
        .answers
        .iter()
        .filter(|(_, answer)| question.depends_on.contains(&answer.question_id))
        .map(|(kind, answer)| (*kind, answer))
        .collect::<Vec<_>>();
    let depended = earlier
        .iter()
        .map(|(_, answer)| *answer)
        .collect::<Vec<_>>();
    if let Some(source) = host.cited_source(question, &depended)? {
        shown.extend(source.evidence_ids);
        user = format!("{user}\n{}", source.markdown);
    }
    if question.kind == QuestionKind::RemediationPlan && !earlier.is_empty() {
        let rendered = earlier_answers(&earlier, &host.view.source_digest)?;
        shown.extend(rendered.evidence_ids);
        user = format!("{user}\n{}", rendered.markdown);
    }
    review.known.extend(shown);
    Ok(user)
}
