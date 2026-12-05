//! Revising a held answer: a rejected answer is held, and the reviewer's
//! next `answer_question` call with `revise` set sends only the claims and
//! recommendations it replaces or adds, under their refs, and the refs it
//! removes.

use std::collections::BTreeSet;

use serde_json::Value;

use super::answer_tool::ANSWER_TOOL;

/// The answer a call stands for: with `revise` and a held rejected answer,
/// the held answer with the call's items merged in by ref; otherwise the
/// call itself. The result has no `revise` or `remove` field.
pub(super) fn draft_answer(held: Option<&Value>, arguments: &Value) -> Value {
    let Some(fields) = arguments.as_object() else {
        return arguments.clone();
    };
    let mut call = fields.clone();
    let revise = call.remove("revise") == Some(Value::Bool(true));
    let remove = call.remove("remove");
    let Some(mut draft) = held.filter(|_| revise).and_then(Value::as_object).cloned() else {
        return Value::Object(call);
    };
    let removed = remove
        .as_ref()
        .and_then(Value::as_array)
        .map(|refs| {
            refs.iter()
                .filter_map(Value::as_str)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    let ref_of = |item: &Value| item["ref"].as_str().map(str::to_string);
    for list in ["claims", "recommendations"] {
        let mut items = draft
            .remove(list)
            .and_then(|items| match items {
                Value::Array(items) => Some(items),
                _ => None,
            })
            .unwrap_or_default();
        for item in call
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match items
                .iter_mut()
                .find(|held| ref_of(held).is_some() && ref_of(held) == ref_of(item))
            {
                Some(held) => *held = item.clone(),
                None => items.push(item.clone()),
            }
        }
        items.retain(|item| {
            !ref_of(item).is_some_and(|reference| removed.contains(reference.as_str()))
        });
        draft.insert(list.to_string(), Value::Array(items));
    }
    for field in ["ranking", "verdicts", "set_aside"] {
        if let Some(value) = call.remove(field) {
            draft.insert(field.to_string(), value);
        }
    }
    Value::Object(draft)
}

/// What a held answer holds, by ref, for the rejection message.
pub(super) fn held_summary(draft: &Value) -> String {
    let refs = |list: &str| {
        draft[list]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item["ref"].as_str())
                    .map(|reference| format!("`{reference}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|refs| !refs.is_empty())
            .unwrap_or_else(|| "none".to_string())
    };
    format!(
        "The rejected answer is held (claims {}; recommendations {}). Fix it with one {ANSWER_TOOL} call with revise set, sending only the claims and recommendations that change, whole, under their refs; list refs to drop in remove. Do not resend the rest.",
        refs("claims"),
        refs("recommendations")
    )
}

/// The draft to hold after a rejection, without the claims and
/// recommendations that have no ref: a revision addresses held items by ref,
/// so one without a ref could be neither replaced nor removed.
pub(super) fn addressable(mut draft: Value) -> Value {
    for list in ["claims", "recommendations"] {
        if let Some(items) = draft.get_mut(list).and_then(Value::as_array_mut) {
            items.retain(|item| item["ref"].is_string());
        }
    }
    draft
}
