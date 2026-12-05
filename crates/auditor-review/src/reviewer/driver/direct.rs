//! The direct route: a question's session driven by requests to the
//! route's providers. Each reply's tool calls go to the session in order;
//! the last requests of a question's budget offer only the answer tool.

use super::answer_tool::ANSWER_TOOL;
use super::calls::{Caller, TurnOutcome};
use super::conversation::{answer_now, correction, FINAL_TURNS};
use super::session::QuestionSession;
use super::Ending;
use crate::{CallDispatch, NativeConversationMessage, NativeToolTurn, QuestionAnswer};

/// Asks the question until it is answered or the route or a budget gives
/// out.
pub(super) fn converse(
    session: &mut QuestionSession<'_, '_, '_, '_, '_>,
    caller: &mut Caller<'_>,
) -> Ending {
    let mut turn_number = 0;
    loop {
        turn_number += 1;
        let conversation = &mut session.conversation;
        // The last requests offer only the answer tool, so a question
        // that read until its budget ran out still gets answered.
        if !conversation.answering && caller.requests_left(&conversation.spent) <= FINAL_TURNS {
            conversation.answering = true;
            conversation.history.push(answer_now());
        }
        let tools = if conversation.answering {
            conversation
                .tools
                .iter()
                .filter(|tool| tool.name == ANSWER_TOOL)
                .cloned()
                .collect()
        } else {
            conversation.tools.clone()
        };
        let system = &session.review.system;
        let request =
            conversation.request(turn_number, system, &session.review.cache_scope, caller);
        let input_bytes = conversation.input_bytes(system);
        let dispatch =
            CallDispatch::tool_call(tools).with_conversation(conversation.history.clone());
        let outcome = caller.turn(
            &conversation.question.question_id,
            &request,
            &dispatch,
            input_bytes,
            &mut conversation.spent,
        );
        match outcome {
            TurnOutcome::Turn(turn, target) => {
                if let Some(answer) = take_turn(session, turn) {
                    return Ending::Answered(Box::new(answer), target);
                }
            }
            TurnOutcome::NoCalls => conversation.history.push(correction()),
            TurnOutcome::Spent(reason) => {
                let review_spent = reason.starts_with("the review's");
                session.stop(&reason, review_spent);
                return Ending::Unanswered(reason);
            }
            TurnOutcome::Failed(reason) => {
                session.stop(&reason, true);
                return Ending::Unanswered(reason);
            }
        }
    }
}

/// Runs one reply's tool calls; the accepted answer, if one was given.
fn take_turn(
    session: &mut QuestionSession<'_, '_, '_, '_, '_>,
    turn: NativeToolTurn,
) -> Option<QuestionAnswer> {
    session.start_reply();
    session
        .conversation
        .history
        .push(NativeConversationMessage::Assistant {
            text: turn.text,
            tool_calls: turn.tool_calls.clone(),
        });
    for call in &turn.tool_calls {
        // The history keeps the call as sent.
        let message = session.call(call);
        session.conversation.history.push(message);
    }
    session.take_answer()
}
