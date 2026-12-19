//! `equivalent_duplicate_detection`: functions that do the same things to the
//! same inputs, whatever the order of their independent statements, the
//! names of their locals and parameters, or the temporaries between.
//!
//! A function's effects (what it returns, throws, calls for their effect,
//! and writes outside itself) are hashed as trees: each local read is
//! replaced by the values that reach it, parameters by their order of first
//! use, literals by their kind, and the operands of commutative operators
//! are sorted. Each effect also hashes the branches and loops around it and
//! its rank among effects on the same receiver, whose order matters. Two
//! functions match when most of their effect weight is the same.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use auditor_ast::{is_value_read, AstNode, Binding, BindingKind, Effect, EffectKind, FunctionFlow};

use super::*;

pub(crate) const DETECTOR: &str = "equivalent_duplicate_detection";
/// Matched effect weight over both functions' weight.
const MIN_SIMILARITY_PERCENT: usize = 90;
/// Matched effect weight, in tree nodes.
const MIN_WEIGHT: usize = 50;
const MIN_EFFECTS: usize = 2;
/// A subtree hash shared by more functions than this is common idiom
/// (`return None`, an error check), not a candidate.
const MAX_SHARED: usize = 16;
/// Subtrees this large index candidate pairs.
const INDEX_NODES: usize = 8;
/// One effect's weight cap, so one expanded value does not dominate.
const MAX_EFFECT_WEIGHT: usize = 400;
const MAX_DEPTH: usize = 48;

/// One function's effects, as hashes and weights.
#[derive(Clone, Debug)]
pub(super) struct FunctionPrint {
    /// First and last (line, column) of the function, 1-based.
    start: (usize, usize),
    end: (usize, usize),
    /// Hash and weight of each effect, in source order.
    effects: Vec<(u64, usize)>,
    /// Subtree and effect hashes with parameters unnumbered, for candidate
    /// lookup.
    index: BTreeSet<u64>,
}

impl FunctionPrint {
    fn weight(&self) -> usize {
        self.effects.iter().map(|(_, weight)| weight).sum()
    }
}

/// The prints of every function unit in a file.
pub(super) fn function_prints(root: AstNode<'_>) -> Vec<FunctionPrint> {
    auditor_ast::function_units(root)
        .into_iter()
        .filter_map(function_print)
        .collect()
}

fn function_print(unit: AstNode<'_>) -> Option<FunctionPrint> {
    let flow = FunctionFlow::of(unit);
    let effects = flow.effects();
    if effects.len() < MIN_EFFECTS {
        return None;
    }
    let mut slicer = Slicer::new(&flow);
    let ranks = receiver_ranks(&effects);
    // Unnumbered hashes first: they order the effects for numbering the
    // parameters, so the numbering follows what the function does, not
    // how its source is laid out.
    let mut unnumbered = effects
        .iter()
        .zip(&ranks)
        .enumerate()
        .map(|(index, (effect, rank))| (slicer.effect(effect, *rank, false).0, index))
        .collect::<Vec<_>>();
    unnumbered.sort();
    let mut prints = vec![(0, 0); effects.len()];
    for (anonymous, index) in unnumbered {
        let (hash, weight) = slicer.effect(&effects[index], ranks[index], true);
        prints[index] = (hash, weight.min(MAX_EFFECT_WEIGHT));
        if weight >= INDEX_NODES {
            slicer.index.insert(anonymous);
        }
    }
    let (start_line, start_column) = unit.start_position();
    let (end_line, end_column) = unit.end_position();
    Some(FunctionPrint {
        start: (start_line + 1, start_column + 1),
        end: (end_line + 1, end_column + 1),
        effects: prints,
        index: slicer.index,
    })
}

/// Each effect's rank among the earlier effects on its receiver: two pushes
/// to one list, or two writes to one object, keep their order.
fn receiver_ranks(effects: &[Effect<'_>]) -> Vec<usize> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    effects
        .iter()
        .map(|effect| {
            effect.root.map_or(0, |root| {
                let rank = seen.entry(root).or_default();
                *rank += 1;
                *rank
            })
        })
        .collect()
}

/// Hashes effect trees, expanding local reads into the values that reach
/// them.
struct Slicer<'f, 'a> {
    flow: &'f FunctionFlow<'a>,
    /// Bindings being expanded: a binding met again is loop-carried.
    open: Vec<AstNode<'a>>,
    memo: HashMap<(AstNode<'a>, bool), (u64, usize)>,
    /// Bound values by binding target: without it, `x |= ..` repeated in a
    /// loop expands every order of the bindings that reach one another.
    bound: HashMap<(AstNode<'a>, bool), (u64, usize)>,
    /// Parameter (binding target) to its order of first use.
    parameters: HashMap<AstNode<'a>, usize>,
    index: BTreeSet<u64>,
}

impl<'f, 'a> Slicer<'f, 'a> {
    fn new(flow: &'f FunctionFlow<'a>) -> Self {
        Self {
            flow,
            open: Vec::new(),
            memo: HashMap::new(),
            bound: HashMap::new(),
            parameters: HashMap::new(),
            index: BTreeSet::new(),
        }
    }

    /// An effect's hash and weight; `numbered` tells parameters apart.
    fn effect(&mut self, effect: &Effect<'a>, rank: usize, numbered: bool) -> (u64, usize) {
        let kind = match effect.kind {
            EffectKind::Return => "return",
            EffectKind::Throw => "throw",
            EffectKind::Call => "call",
            EffectKind::Write => "write",
        };
        let mut parts = vec![fnv1a_hash(kind), rank as u64];
        let mut weight = 1;
        for part in [effect.target, effect.value].into_iter().flatten() {
            let (hash, size) = self.node(part, numbered, 0);
            parts.push(hash);
            weight += size;
        }
        for guard in &effect.guards {
            let test = guard
                .test
                .map_or((0, 0), |test| self.node(test, numbered, 0));
            parts.push(hash_window([
                fnv1a_hash(guard.node.kind()),
                guard.branch as u64,
                test.0,
            ]));
            weight += test.1 + 1;
        }
        (hash_window(parts), weight)
    }

    fn node(&mut self, node: AstNode<'a>, numbered: bool, depth: usize) -> (u64, usize) {
        if let Some(known) = self.memo.get(&(node, numbered)) {
            return *known;
        }
        let result = if depth > MAX_DEPTH {
            (fnv1a_hash("<deep>"), 1)
        } else {
            self.compute(node, numbered, depth + 1)
        };
        if !numbered && result.1 >= INDEX_NODES {
            self.index.insert(result.0);
        }
        self.memo.insert((node, numbered), result);
        result
    }

    fn compute(&mut self, node: AstNode<'a>, numbered: bool, depth: usize) -> (u64, usize) {
        if node.kind() == "parenthesized_expression" && node.named_child_count() == 1 {
            if let Some(inner) = node.named_child(0) {
                return self.node(inner, numbered, depth);
            }
        }
        if is_value_read(node) {
            let reaching = self.flow.reaching(node);
            if !reaching.is_empty() {
                return self.reaching(&reaching, numbered, depth);
            }
        }
        if node.child_count() == 0 {
            return leaf(node);
        }
        let children = node
            .children()
            .filter(|child| !child.kind().contains("comment") && !is_punctuation(*child))
            .collect::<Vec<_>>();
        let mut hashes = children
            .iter()
            .map(|child| self.node(*child, numbered, depth))
            .collect::<Vec<_>>();
        if is_commutative(node) && hashes.len() == 3 {
            // [left, operator, right]: order the operands by their
            // unnumbered hashes, which do not depend on the numbering.
            let left = self.node(children[0], false, depth).0;
            let right = self.node(children[2], false, depth).0;
            if right < left {
                hashes.swap(0, 2);
            }
        }
        let size = hashes.iter().map(|(_, size)| size).sum::<usize>() + 1;
        let hash = hash_window(
            std::iter::once(fnv1a_hash(node.kind())).chain(hashes.iter().map(|(hash, _)| *hash)),
        );
        (hash, size.min(MAX_EFFECT_WEIGHT * 4))
    }

    /// The values the reaching bindings give a read, unordered.
    fn reaching(&mut self, reaching: &[Binding<'a>], numbered: bool, depth: usize) -> (u64, usize) {
        let mut values = reaching
            .iter()
            .map(|binding| self.binding(binding, numbered, depth))
            .collect::<Vec<_>>();
        values.sort();
        values.dedup();
        if let [single] = values.as_slice() {
            return *single;
        }
        let size = values.iter().map(|(_, size)| size).sum::<usize>() + 1;
        let hash = hash_window(
            std::iter::once(fnv1a_hash("<either>")).chain(values.iter().map(|(hash, _)| *hash)),
        );
        (hash, size)
    }

    fn binding(&mut self, binding: &Binding<'a>, numbered: bool, depth: usize) -> (u64, usize) {
        if self.open.contains(&binding.target) {
            return (fnv1a_hash("<carried>"), 1);
        }
        if binding.kind == BindingKind::Parameter {
            if !numbered {
                return (fnv1a_hash("<parameter>"), 1);
            }
            let next = self.parameters.len();
            let number = *self.parameters.entry(binding.target).or_insert(next);
            return (hash_window([fnv1a_hash("<parameter>"), number as u64]), 1);
        }
        let Some(value) = binding.value else {
            return (fnv1a_hash("<unset>"), 1);
        };
        if let Some(known) = self.bound.get(&(binding.target, numbered)) {
            return *known;
        }
        self.open.push(binding.target);
        let (value_hash, size) = self.node(value, numbered, depth);
        let result = match binding.kind {
            BindingKind::LoopVariable => {
                (hash_window([fnv1a_hash("<each>"), value_hash]), size + 1)
            }
            BindingKind::Augmented => {
                // `x += v`: the earlier value of `x` flows on with `v`.
                let earlier = self.flow.reaching(binding.target);
                let (earlier, earlier_size) = if earlier.is_empty() {
                    (fnv1a_hash("<unset>"), 1)
                } else {
                    self.reaching(&earlier, numbered, depth)
                };
                (
                    hash_window([fnv1a_hash("<append>"), earlier, value_hash]),
                    size + earlier_size + 1,
                )
            }
            _ => (value_hash, size),
        };
        self.open.pop();
        self.bound.insert((binding.target, numbered), result);
        result
    }
}

fn leaf(node: AstNode<'_>) -> (u64, usize) {
    let text = node.text().trim();
    let hash = match classify_token(node.kind(), text) {
        TokenKind::Literal => fnv1a_hash("<literal>"),
        TokenKind::Identifier | TokenKind::Syntax => fnv1a_hash(text),
    };
    (hash, 1)
}

fn is_punctuation(node: AstNode<'_>) -> bool {
    !node.is_named() && matches!(node.text(), "(" | ")" | "," | ";" | "{" | "}" | "[" | "]")
}

/// A binary operation whose operands can swap: not `+` on strings.
fn is_commutative(node: AstNode<'_>) -> bool {
    let Some(operator) = node
        .child_by_field_name("operator")
        .or_else(|| node.child(1))
    else {
        return false;
    };
    let swappable = matches!(
        operator.text(),
        "*" | "&" | "|" | "^" | "&&" | "||" | "==" | "!=" | "===" | "!==" | "and" | "or"
    ) || operator.text() == "+"
        && node.children().all(|operand| {
            !operand.kind().contains("string") && !operand.kind().contains("template")
        });
    swappable
        && matches!(
            node.kind(),
            "binary_expression" | "binary_operator" | "boolean_operator"
        )
}

/// A matched pair of functions: indexes into the flat function list.
struct FlowPair {
    left: usize,
    right: usize,
    similarity: usize,
    matched: usize,
    effects: usize,
    reordered: usize,
}

pub(super) fn find_equivalent_clones(files: &[TokenizedFile]) -> Vec<Finding> {
    let functions = files
        .iter()
        .enumerate()
        .flat_map(|(file, tokenized)| {
            tokenized
                .functions
                .iter()
                .filter_map(move |print| Some((function_occurrence(files, file, print)?, print)))
        })
        .filter(|(occurrence, print)| {
            print.weight() >= MIN_WEIGHT && occurrence_line_count(files, *occurrence) >= MIN_LINES
        })
        .collect::<Vec<_>>();
    let candidates = candidate_pairs(files, &functions);
    let pairs = candidates
        .into_iter()
        .filter_map(|(left, right)| flow_pair(left, functions[left].1, right, functions[right].1))
        .collect::<Vec<_>>();
    join_flow_pairs(&functions, pairs)
        .into_iter()
        .filter_map(|class| equivalent_finding(files, class))
        .collect()
}

/// Pairs of functions in one package sharing an indexed subtree that is
/// not common idiom.
fn candidate_pairs(
    files: &[TokenizedFile],
    functions: &[(CloneOccurrence, &FunctionPrint)],
) -> BTreeSet<(usize, usize)> {
    let mut by_hash: HashMap<u64, Vec<usize>> = HashMap::new();
    for (index, (_, print)) in functions.iter().enumerate() {
        for hash in &print.index {
            by_hash.entry(*hash).or_default().push(index);
        }
    }
    let package = |index: usize| &files[functions[index].0.file].package;
    by_hash
        .values()
        .filter(|holders| (2..=MAX_SHARED).contains(&holders.len()))
        .flat_map(|holders| {
            holders
                .iter()
                .enumerate()
                .flat_map(move |(position, left)| {
                    holders[position + 1..]
                        .iter()
                        .map(move |right| (*left, *right))
                })
        })
        .filter(|(left, right)| package(*left) == package(*right))
        .collect()
}

/// The token span of a function's body.
fn function_occurrence(
    files: &[TokenizedFile],
    file: usize,
    print: &FunctionPrint,
) -> Option<CloneOccurrence> {
    let tokens = &files[file].tokens;
    let start =
        tokens.partition_point(|token| (token.start_line, token.start_column) < print.start);
    let end = tokens.partition_point(|token| (token.end_line, token.end_column) <= print.end);
    (start < end).then_some(CloneOccurrence { file, start, end })
}

fn flow_pair(
    left: usize,
    left_print: &FunctionPrint,
    right: usize,
    right_print: &FunctionPrint,
) -> Option<FlowPair> {
    let mut available: HashMap<u64, Vec<usize>> = HashMap::new();
    for (position, (hash, _)) in right_print.effects.iter().enumerate().rev() {
        available.entry(*hash).or_default().push(position);
    }
    let mut matched_positions = Vec::new();
    let mut matched = 0;
    for (hash, weight) in &left_print.effects {
        if let Some(position) = available.get_mut(hash).and_then(Vec::pop) {
            matched_positions.push(position);
            matched += weight;
        }
    }
    let similarity = 200 * matched / (left_print.weight() + right_print.weight()).max(1);
    if matched < MIN_WEIGHT
        || matched_positions.len() < MIN_EFFECTS
        || similarity < MIN_SIMILARITY_PERCENT
    {
        return None;
    }
    let in_order = longest_increasing(&matched_positions);
    Some(FlowPair {
        left,
        right,
        similarity,
        matched,
        effects: matched_positions.len(),
        reordered: matched_positions.len() - in_order,
    })
}

/// The length of the longest strictly increasing subsequence.
fn longest_increasing(values: &[usize]) -> usize {
    let mut tails: Vec<usize> = Vec::new();
    for value in values {
        let position = tails.partition_point(|tail| tail < value);
        if position == tails.len() {
            tails.push(*value);
        } else {
            tails[position] = *value;
        }
    }
    tails.len()
}

struct FlowClass {
    occurrences: Vec<CloneOccurrence>,
    similarity: usize,
    matched: usize,
    effects: usize,
    reordered: usize,
}

/// Joins pairs that share a function into classes.
fn join_flow_pairs(
    functions: &[(CloneOccurrence, &FunctionPrint)],
    pairs: Vec<FlowPair>,
) -> Vec<FlowClass> {
    let mut roots = (0..functions.len()).collect::<Vec<_>>();
    for pair in &pairs {
        let (left, right) = (
            classes::find_root(&mut roots, pair.left),
            classes::find_root(&mut roots, pair.right),
        );
        roots[left.max(right)] = left.min(right);
    }
    let mut classes: BTreeMap<usize, FlowClass> = BTreeMap::new();
    for pair in pairs {
        let root = classes::find_root(&mut roots, pair.left);
        let class = classes.entry(root).or_insert(FlowClass {
            occurrences: Vec::new(),
            similarity: usize::MAX,
            matched: usize::MAX,
            effects: usize::MAX,
            reordered: 0,
        });
        class.occurrences.push(functions[pair.left].0);
        class.occurrences.push(functions[pair.right].0);
        class.similarity = class.similarity.min(pair.similarity);
        class.matched = class.matched.min(pair.matched);
        class.effects = class.effects.min(pair.effects);
        class.reordered = class.reordered.max(pair.reordered);
    }
    classes
        .into_values()
        .map(|mut class| {
            class.occurrences.sort();
            class.occurrences.dedup();
            class
        })
        .collect()
}

fn equivalent_finding(files: &[TokenizedFile], class: FlowClass) -> Option<Finding> {
    let report = classes::JoinedReport {
        title: "Functions compute the same effects from the same inputs",
        recommendation: "Consolidate the functions into one when they implement one concept, passing what differs (a literal, a type, a callee) as a parameter; their names, locals, and statement order do not change what they do.",
        anchor: "flow-clone",
        matched: class.matched,
        parameters: 0,
        evidence: vec![
            ("matched_weight", class.matched),
            ("matched_effects", class.effects),
            ("similarity_percent", class.similarity),
            ("reordered", class.reordered),
        ],
    };
    classes::joined_finding(
        "equivalent_duplicate_detection",
        files,
        &class.occurrences,
        report,
        |count| {
            let reordered = match class.reordered {
                0 => String::new(),
                reordered => format!(", {reordered} of them in a different order"),
            };
            format!(
                "{count} functions share {} effects ({}% or more of their dataflow){reordered}.",
                class.effects, class.similarity
            )
        },
    )
}

#[cfg(test)]
#[path = "duplication_flow_tests.rs"]
mod tests;
