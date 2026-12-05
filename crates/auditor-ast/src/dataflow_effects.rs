//! What a function does that outlives it: the values it returns, yields, or
//! throws, the calls whose results it drops, and the members and elements
//! it writes. Each effect carries the branches and loops around it.
//! Findings-free.

use super::bindings::{is_member, is_read};
use super::shapes::{list_items, loop_target_and_iterable, target_and_value, BINDING_KINDS};
use super::values::{call_receiver, is_name};
use super::{
    is_anonymous_function, is_named_function, FunctionFlow, CONDITIONAL_KINDS, LOOP_KINDS,
};
use crate::AstNode;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EffectKind {
    /// A returned or yielded value, or an expression-bodied function's body.
    Return,
    Throw,
    /// A call whose result is not used.
    Call,
    /// A write to a member or element.
    Write,
}

/// One thing a function does that outlives it.
#[derive(Clone, Debug)]
pub struct Effect<'a> {
    pub kind: EffectKind,
    /// The returned or thrown value, the call, or the value written.
    pub value: Option<AstNode<'a>>,
    /// The member or element written.
    pub target: Option<AstNode<'a>>,
    /// The name an effect acts on: a call's receiver root (`xs` in
    /// `xs.push(x)`, `self` in `self.items.clear()`), or a written member's.
    pub root: Option<&'a str>,
    /// The branches, loops, handlers, and anonymous functions around the
    /// effect, outermost first.
    pub guards: Vec<Guard<'a>>,
    pub node: AstNode<'a>,
}

/// A branch, loop, handler, or anonymous function an effect runs inside.
#[derive(Clone, Copy, Debug)]
pub struct Guard<'a> {
    pub node: AstNode<'a>,
    /// What decides whether the effect runs: a condition, a case's value, a
    /// loop's iterable.
    pub test: Option<AstNode<'a>>,
    /// Which of `node`'s named children holds the effect.
    pub branch: usize,
}

const RETURN_KINDS: &[&str] = &[
    "return_statement",
    "return_expression",
    "yield_statement",
    "yield_expression",
    "yield",
];

const THROW_KINDS: &[&str] = &["throw_statement", "throw_expression", "raise_statement"];

/// Calls, by kind.
const CALL_KINDS: &[&str] = &[
    "call_expression",
    "call",
    "method_invocation",
    "invocation_expression",
    "macro_invocation",
];

/// Wrappers a statement's call or assignment may sit in.
const WRAPPER_KINDS: &[&str] = &[
    "await_expression",
    "await",
    "parenthesized_expression",
    "try_expression",
];

/// The functions whose effects are compared: named functions, and
/// anonymous functions bound to a name (`const parse = (..) => {..}`,
/// `handler: function (..) {..}`) outside any other.
pub fn function_units(root: AstNode<'_>) -> Vec<AstNode<'_>> {
    let mut units = Vec::new();
    collect_units(root, false, &mut units);
    units
}

fn collect_units<'a>(node: AstNode<'a>, inside: bool, units: &mut Vec<AstNode<'a>>) {
    for child in node.named_children() {
        let unit = is_named_function(child) || !inside && is_bound_anonymous(child);
        if unit {
            units.push(child);
        }
        collect_units(child, inside || unit, units);
    }
}

fn is_bound_anonymous(node: AstNode<'_>) -> bool {
    is_anonymous_function(node)
        && node.parent().is_some_and(|parent| {
            matches!(
                parent.kind(),
                "variable_declarator"
                    | "assignment_expression"
                    | "assignment"
                    | "pair"
                    | "public_field_definition"
                    | "field_definition"
            )
        })
}

/// A bare name read as a value: not a binding's target, a member name, a
/// key, or a label.
pub fn is_value_read(node: AstNode<'_>) -> bool {
    is_name(node) && is_read(node)
}

impl<'a> FunctionFlow<'a> {
    /// The scope's effects in source order.
    pub fn effects(&self) -> Vec<Effect<'a>> {
        let mut effects = Vec::new();
        if let Some(value) = expression_body(self.scope) {
            effects.push(self.effect(EffectKind::Return, Some(value), None, None, value));
        }
        self.collect(self.scope, &mut effects);
        effects.sort_by_key(|effect| effect.node.start_byte());
        effects
    }

    fn collect(&self, node: AstNode<'a>, effects: &mut Vec<Effect<'a>>) {
        for child in node.named_children() {
            if is_named_function(child) {
                continue;
            }
            if let Some(effect) = self.effect_of(child) {
                effects.push(effect);
            }
            self.collect(child, effects);
        }
    }

    fn effect_of(&self, node: AstNode<'a>) -> Option<Effect<'a>> {
        self.exit_of(node).or_else(|| self.action_of(node))
    }

    /// A value leaving the function: returned, yielded, or thrown, an
    /// anonymous function's expression body, or a Rust block's tail.
    fn exit_of(&self, node: AstNode<'a>) -> Option<Effect<'a>> {
        let (kind, value, at) = if RETURN_KINDS.contains(&node.kind()) {
            let value = node
                .named_children()
                .find(|child| !child.kind().contains("comment"));
            (EffectKind::Return, value, node)
        } else if THROW_KINDS.contains(&node.kind()) {
            (EffectKind::Throw, node.named_child(0), node)
        } else if is_rust_tail(node) {
            (EffectKind::Return, Some(node), node)
        } else {
            let value = expression_body(node).filter(|_| node != self.scope)?;
            (EffectKind::Return, Some(value), value)
        };
        Some(self.effect(kind, value, None, None, at))
    }

    /// A call whose result is dropped, or a write to a member, an element,
    /// or a Go named result (which a bare `return` returns).
    fn action_of(&self, node: AstNode<'a>) -> Option<Effect<'a>> {
        let kind = node.kind();
        if CALL_KINDS.contains(&kind) && result_dropped(node) {
            let root = call_receiver(node).and_then(root_name);
            return Some(self.effect(EffectKind::Call, Some(node), None, root, node));
        }
        if !BINDING_KINDS.iter().any(|(binding, _)| *binding == kind) {
            return None;
        }
        let (target, value) = target_and_value(node);
        let results = named_results(self.scope);
        let target = list_items(target?).into_iter().find(|item| {
            is_member(*item)
                || is_dereference(*item)
                || is_name(*item) && results.contains(&item.text())
        })?;
        Some(self.effect(
            EffectKind::Write,
            value,
            Some(target),
            root_name(target),
            node,
        ))
    }

    fn effect(
        &self,
        kind: EffectKind,
        value: Option<AstNode<'a>>,
        target: Option<AstNode<'a>>,
        root: Option<&'a str>,
        node: AstNode<'a>,
    ) -> Effect<'a> {
        Effect {
            kind,
            value,
            target,
            root,
            guards: self.guards(node),
            node,
        }
    }

    fn guards(&self, node: AstNode<'a>) -> Vec<Guard<'a>> {
        let mut guards = Vec::new();
        let mut child = node;
        while let Some(parent) = child.parent() {
            if parent == self.scope {
                break;
            }
            if is_guard(parent) {
                guards.push(Guard {
                    node: parent,
                    test: guard_test(parent).filter(|test| *test != child),
                    branch: parent
                        .named_children()
                        .position(|candidate| candidate == child)
                        .unwrap_or(0),
                });
            }
            child = parent;
        }
        guards.reverse();
        guards
    }
}

fn is_guard(node: AstNode<'_>) -> bool {
    CONDITIONAL_KINDS.contains(&node.kind())
        || LOOP_KINDS.contains(&node.kind())
        || is_anonymous_function(node)
}

fn guard_test(node: AstNode<'_>) -> Option<AstNode<'_>> {
    if LOOP_KINDS.contains(&node.kind()) {
        if let (_, Some(iterable)) = loop_target_and_iterable(node) {
            return Some(iterable);
        }
    }
    ["condition", "value", "pattern", "subject"]
        .iter()
        .find_map(|field| node.child_by_field_name(field))
}

/// An expression-bodied anonymous function's body: `x + 1` in `x => x + 1`.
fn expression_body(function: AstNode<'_>) -> Option<AstNode<'_>> {
    if !is_anonymous_function(function) {
        return None;
    }
    let body = function.child_by_field_name("body")?;
    (!body.kind().contains("block") && body.kind() != "statement_block").then_some(body)
}

/// Whether a call's value is dropped: it is a statement of its own, maybe
/// awaited, parenthesized, deferred, or `?`-propagated.
fn result_dropped(call: AstNode<'_>) -> bool {
    let mut node = call;
    while let Some(parent) = node.parent() {
        if matches!(
            parent.kind(),
            "expression_statement" | "defer_statement" | "go_statement"
        ) {
            return true;
        }
        if !WRAPPER_KINDS.contains(&parent.kind()) {
            return false;
        }
        node = parent;
    }
    false
}

/// A Rust block's tail expression, which is the block's value: the last
/// expression without a `;`. A tail branch or loop is not one itself; the
/// tails of its blocks are.
fn is_rust_tail(node: AstNode<'_>) -> bool {
    node.language() == crate::AstLang::Rust
        && node.parent().is_some_and(|block| {
            block.kind() == "block" && block.named_children().last() == Some(node)
        })
        && !node.kind().ends_with("_statement")
        && !node.kind().ends_with("_declaration")
        && !node.kind().ends_with("_item")
        && !node.kind().contains("comment")
        && !matches!(
            node.kind(),
            "if_expression"
                | "match_expression"
                | "block"
                | "unsafe_block"
                | "loop_expression"
                | "while_expression"
                | "for_expression"
                | "return_expression"
        )
}

/// The names of a Go function's named results: `err` in
/// `func run() (err error)`.
fn named_results(function: AstNode<'_>) -> Vec<&str> {
    let Some(results) = function
        .child_by_field_name("result")
        .filter(|result| result.kind() == "parameter_list")
    else {
        return Vec::new();
    };
    results
        .named_children()
        .flat_map(|declaration| declaration.named_children())
        .filter(|name| name.kind() == "identifier")
        .map(|name| name.text())
        .collect()
}

fn is_dereference(node: AstNode<'_>) -> bool {
    matches!(node.kind(), "pointer_expression" | "unary_expression") && node.text().starts_with('*')
}

/// The name at the root of a receiver or written target: `xs` in
/// `xs.items[0]`, `self` in `self.total`.
fn root_name(node: AstNode<'_>) -> Option<&str> {
    let mut current = node;
    for _ in 0..32 {
        if is_name(current) || matches!(current.kind(), "this" | "self" | "base" | "super") {
            return Some(current.text());
        }
        current = [
            "object",
            "operand",
            "value",
            "expression",
            "argument",
            "function",
        ]
        .iter()
        .find_map(|field| current.child_by_field_name(field))
        .or_else(|| current.named_child(0))?;
    }
    None
}
