//! Gapped clones: two regions whose normalized tokens agree in runs that
//! short edits separate (an inserted, deleted, or changed statement). The
//! exact matcher stops at the first difference, so it reports such a pair
//! as two shorter clones, or not at all when no run reaches its minimum.
//!
//! Short seed windows shared by two functions are extended into maximal
//! runs; runs that follow each other in both regions, with at most
//! [`MAX_GAP_TOKENS`] skipped on either side, chain into one region pair.
//! A pair is a clone when its runs cover at least [`MIN_TOKENS`] tokens and
//! [`MIN_SIMILARITY_PERCENT`] of both regions, counting only tokens that
//! keep one consistent renaming;
//! pairs that share a region join one class. A reported class supersedes the
//! exact clones it contains ([`drop_superseded_clones`]).

use std::cmp::Reverse;

use super::*;

/// Tokens a seed window spans: short enough that a run between two edits
/// still seeds.
const SEED_TOKENS: usize = 12;
/// Tokens an edit may skip on either side between two runs.
const MAX_GAP_TOKENS: usize = 24;
/// A seed shared by more windows than this is an idiom, not a clone.
const MAX_SEED_LOCATIONS: usize = 16;
/// Runs kept per function pair, longest first, to bound the chaining.
const MAX_RUNS: usize = 256;
/// Share of both regions' tokens the runs must cover.
const MIN_SIMILARITY_PERCENT: usize = 75;

/// A maximal stretch where both regions' normalized tokens agree.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Run {
    left: usize,
    right: usize,
    length: usize,
}

impl Run {
    fn left_end(self) -> usize {
        self.left + self.length
    }

    fn right_end(self) -> usize {
        self.right + self.length
    }

    /// `next` without the tokens it shares with this run at its start,
    /// when what remains continues this run after an edit both regions can
    /// skip within the gap budget. Two runs can share boundary tokens: an
    /// inserted `count = f(count, 3)` after `count = f(count, x) }` lets
    /// either run claim the repeated tokens.
    fn continued_by(self, next: Run) -> Option<Run> {
        let shared = self
            .left_end()
            .saturating_sub(next.left)
            .max(self.right_end().saturating_sub(next.right));
        if shared >= next.length {
            return None;
        }
        let next = Run {
            left: next.left + shared,
            right: next.right + shared,
            length: next.length - shared,
        };
        (next.left - self.left_end() <= MAX_GAP_TOKENS
            && next.right - self.right_end() <= MAX_GAP_TOKENS)
            .then_some(next)
    }
}

/// (left file, left function, right file, right function).
type FunctionPair = (usize, usize, usize, usize);

pub(crate) const DETECTOR: &str = "near_duplicate_detection";

/// Regions that agree in runs around short edits: a pair, or the class
/// pairs that share a region join.
struct GappedClass {
    occurrences: Vec<CloneOccurrence>,
    /// Fewest tokens any joined pair matched.
    matched: usize,
    /// Lowest similarity of any joined pair.
    similarity: usize,
    /// Most edits of any joined pair.
    edits: usize,
    /// Most differing bindings of any joined pair.
    parameters: usize,
}

pub(super) fn find_gapped_clones(files: &[TokenizedFile]) -> Vec<Finding> {
    let mut seeds: BTreeMap<FunctionPair, BTreeSet<(usize, usize)>> = BTreeMap::new();
    for locations in seed_windows(files, SEED_TOKENS)
        .values()
        .filter(|locations| (2..=MAX_SEED_LOCATIONS).contains(&locations.len()))
    {
        for (index, left) in locations.iter().enumerate() {
            for right in &locations[index + 1..] {
                if files[left.file].package != files[right.file].package {
                    continue;
                }
                let owner = |location: &WindowLocation| {
                    files[location.file].tokens[location.start]
                        .function_owner
                        .unwrap_or_default()
                };
                seeds
                    .entry((left.file, owner(left), right.file, owner(right)))
                    .or_default()
                    .insert((left.start, right.start));
            }
        }
    }
    let mut pairs = Vec::new();
    for ((left_file, _, right_file, _), seeds) in seeds {
        let runs = runs(files, left_file, right_file, &seeds);
        pairs.extend(
            chains(runs)
                .unwrap_or_default()
                .iter()
                .filter_map(|chain| gapped_pair(files, left_file, right_file, chain)),
        );
    }
    join_classes(pairs)
        .into_iter()
        .filter_map(|class| gapped_finding(files, class))
        .collect()
}

/// Each seed extended to the maximal run around it, within both functions.
fn runs(
    files: &[TokenizedFile],
    left_file: usize,
    right_file: usize,
    seeds: &BTreeSet<(usize, usize)>,
) -> Vec<Run> {
    let (left_tokens, right_tokens) = (&files[left_file].tokens, &files[right_file].tokens);
    let mut runs = BTreeSet::new();
    let mut extended: BTreeMap<isize, Vec<Run>> = BTreeMap::new();
    for &(left, right) in seeds {
        let diagonal = right as isize - left as isize;
        let inside = |run: &Run| run.left <= left && left < run.left_end();
        if extended
            .get(&diagonal)
            .is_some_and(|runs| runs.iter().any(inside))
        {
            continue;
        }
        let run = extend(left_tokens, right_tokens, left, right);
        let overlaps_itself = left_file == right_file
            && ranges_overlap((run.left, run.left_end()), (run.right, run.right_end()));
        if run.length >= SEED_TOKENS && !overlaps_itself {
            runs.insert(run);
        }
        extended.entry(diagonal).or_default().push(run);
    }
    let mut runs = runs.into_iter().collect::<Vec<_>>();
    if runs.len() > MAX_RUNS {
        runs.sort_by_key(|run| (Reverse(run.length), *run));
        runs.truncate(MAX_RUNS);
        runs.sort();
    }
    runs
}

/// The run through `(left, right)` over which both functions' normalized
/// tokens agree.
fn extend(
    left_tokens: &[DetectionToken],
    right_tokens: &[DetectionToken],
    left: usize,
    right: usize,
) -> Run {
    let (left_owner, right_owner) = (
        left_tokens[left].function_owner,
        right_tokens[right].function_owner,
    );
    let agree = |left: usize, right: usize| match (left_tokens.get(left), right_tokens.get(right)) {
        (Some(left), Some(right)) => {
            left.hash == right.hash
                && left.kind == right.kind
                && left.function_owner == left_owner
                && right.function_owner == right_owner
        }
        _ => false,
    };
    let mut before = 0;
    while before < left.min(right) && agree(left - before - 1, right - before - 1) {
        before += 1;
    }
    let (left, right) = (left - before, right - before);
    let mut length = 0;
    while agree(left + length, right + length) {
        length += 1;
    }
    Run {
        left,
        right,
        length,
    }
}

/// Chains of runs, best first: each takes the longest total of runs that
/// follow one another, then retires every run its regions touch.
fn chains(runs: Vec<Run>) -> Option<Vec<Vec<Run>>> {
    let mut retired = vec![false; runs.len()];
    let mut chains = Vec::new();
    loop {
        let best = best_totals(&runs, &retired);
        let Some((last, (total, _))) = best
            .iter()
            .enumerate()
            .max_by_key(|(index, (total, _))| (*total, Reverse(*index)))
        else {
            break;
        };
        if *total < MIN_TOKENS {
            break;
        }
        let chain = trace_chain(&runs, &best, last)?;
        retire_touched(&runs, &chain, &mut retired);
        chains.push(chain);
    }
    Some(chains)
}

/// For each run, the longest total of a chain ending at it among runs not
/// retired, and the run before it in that chain.
fn best_totals(runs: &[Run], retired: &[bool]) -> Vec<(usize, Option<usize>)> {
    let mut best: Vec<(usize, Option<usize>)> = Vec::with_capacity(runs.len());
    for (index, run) in runs.iter().enumerate() {
        if retired[index] {
            best.push((0, None));
            continue;
        }
        let entry = runs[..index]
            .iter()
            .enumerate()
            .filter(|(previous, _)| !retired[*previous])
            .filter_map(|(previous, earlier)| {
                let trimmed = earlier.continued_by(*run)?;
                Some((best[previous].0 + trimmed.length, Some(previous)))
            })
            .fold((run.length, None), |entry, candidate| {
                if candidate.0 > entry.0 {
                    candidate
                } else {
                    entry
                }
            });
        best.push(entry);
    }
    best
}

/// The chain ending at `last`, each run trimmed against the one before it.
fn trace_chain(runs: &[Run], best: &[(usize, Option<usize>)], last: usize) -> Option<Vec<Run>> {
    let mut order = vec![last];
    while let Some(previous) = best[*order.last().unwrap_or(&last)].1 {
        order.push(previous);
    }
    let mut chain: Vec<Run> = Vec::with_capacity(order.len());
    for index in order.into_iter().rev() {
        // A run's trim depends only on its predecessor's end, which
        // trimming (a start) never moves.
        let run = match chain.last() {
            Some(previous) => previous.continued_by(runs[index])?,
            None => runs[index],
        };
        chain.push(run);
    }
    Some(chain)
}

/// Retires every run that overlaps either region `chain` spans.
fn retire_touched(runs: &[Run], chain: &[Run], retired: &mut [bool]) {
    let (Some(first), Some(end)) = (chain.first(), chain.last()) else {
        return;
    };
    let left_span = (first.left, end.left_end());
    let right_span = (first.right, end.right_end());
    for (index, run) in runs.iter().enumerate() {
        if ranges_overlap(left_span, (run.left, run.left_end()))
            || ranges_overlap(right_span, (run.right, run.right_end()))
        {
            retired[index] = true;
        }
    }
}

/// The region pair a chain aligns, when its runs cover enough of both
/// regions under one consistent renaming.
fn gapped_pair(
    files: &[TokenizedFile],
    left_file: usize,
    right_file: usize,
    chain: &[Run],
) -> Option<GappedClass> {
    let (first, end) = (chain.first()?, chain.last()?);
    if chain.len() < 2 {
        return None;
    }
    let left = CloneOccurrence {
        file: left_file,
        start: first.left,
        end: end.left_end(),
    };
    let right = CloneOccurrence {
        file: right_file,
        start: first.right,
        end: end.right_end(),
    };
    if left_file == right_file && ranges_overlap((left.start, left.end), (right.start, right.end)) {
        return None;
    }
    // A token that breaks the one consistent renaming belongs to an edit:
    // a run can extend into an inserted statement whose first name
    // normalizes like the name the other region continues with.
    let (left_tokens, right_tokens) = (&files[left_file].tokens, &files[right_file].tokens);
    let mut mapping = AlphaMap::default();
    let mut parameters = BTreeSet::new();
    let mut matched = 0;
    for run in chain {
        let left_run = &left_tokens[run.left..run.left_end()];
        let right_run = &right_tokens[run.right..run.right_end()];
        matched += left_run
            .iter()
            .zip(right_run)
            .filter(|(left, right)| tokens_match(**left, **right, &mut mapping))
            .count();
        parameters.extend(binding_differences(left_run, right_run));
    }
    let similarity = 200 * matched / ((left.end - left.start) + (right.end - right.start));
    if matched < MIN_TOKENS
        || similarity < MIN_SIMILARITY_PERCENT
        || occurrence_line_count(files, left) < MIN_LINES
        || occurrence_line_count(files, right) < MIN_LINES
    {
        return None;
    }
    Some(GappedClass {
        occurrences: vec![left, right],
        matched,
        similarity,
        edits: chain.len() - 1,
        parameters: parameters.len(),
    })
}

/// Joins pairs that share a region (overlapping occurrences in one file)
/// into classes, each region the span of the occurrences it joins.
fn join_classes(pairs: Vec<GappedClass>) -> Vec<GappedClass> {
    let mut roots = overlap_roots(&pairs);
    let mut classes: BTreeMap<usize, GappedClass> = BTreeMap::new();
    for (index, pair) in pairs.into_iter().enumerate() {
        let root = find_root(&mut roots, index);
        match classes.get_mut(&root) {
            Some(class) => class.absorb(pair),
            None => {
                classes.insert(root, pair);
            }
        }
    }
    classes
        .into_values()
        .map(|mut class| {
            class.occurrences = merged_spans(std::mem::take(&mut class.occurrences));
            class
        })
        .collect()
}

impl GappedClass {
    /// Adds `pair`'s occurrences, keeping the weakest match and the most
    /// edits and parameters among the pairs joined.
    fn absorb(&mut self, pair: GappedClass) {
        self.occurrences.extend(pair.occurrences);
        self.matched = self.matched.min(pair.matched);
        self.similarity = self.similarity.min(pair.similarity);
        self.edits = self.edits.max(pair.edits);
        self.parameters = self.parameters.max(pair.parameters);
    }
}

/// A union-find forest over `pairs`, linking pairs with overlapping
/// occurrences in one file.
fn overlap_roots(pairs: &[GappedClass]) -> Vec<usize> {
    let mut roots = (0..pairs.len()).collect::<Vec<_>>();
    let mut by_file: BTreeMap<usize, Vec<(CloneOccurrence, usize)>> = BTreeMap::new();
    for (index, pair) in pairs.iter().enumerate() {
        for occurrence in &pair.occurrences {
            by_file
                .entry(occurrence.file)
                .or_default()
                .push((*occurrence, index));
        }
    }
    for occurrences in by_file.values_mut() {
        occurrences.sort();
        for (position, (occurrence, index)) in occurrences.iter().enumerate() {
            let overlapping = occurrences[position + 1..]
                .iter()
                .take_while(|(later, _)| later.start < occurrence.end);
            for (_, other) in overlapping {
                let (left, right) = (find_root(&mut roots, *index), find_root(&mut roots, *other));
                roots[left.max(right)] = left.min(right);
            }
        }
    }
    roots
}

pub(super) fn find_root(roots: &mut [usize], mut index: usize) -> usize {
    while roots[index] != index {
        roots[index] = roots[roots[index]];
        index = roots[index];
    }
    index
}

/// `occurrences` with each file's overlapping ones merged into one span.
fn merged_spans(mut occurrences: Vec<CloneOccurrence>) -> Vec<CloneOccurrence> {
    occurrences.sort();
    let mut spans: Vec<CloneOccurrence> = Vec::new();
    for occurrence in occurrences {
        match spans.last_mut() {
            Some(span) if span.file == occurrence.file && occurrence.start < span.end => {
                span.end = span.end.max(occurrence.end);
            }
            _ => spans.push(occurrence),
        }
    }
    spans
}

/// What a detector that joins matched pairs into classes reports for one.
pub(super) struct JoinedReport {
    pub(super) title: &'static str,
    pub(super) recommendation: &'static str,
    /// The finding anchor's prefix.
    pub(super) anchor: &'static str,
    /// The class size the identity records, and its differing bindings.
    pub(super) matched: usize,
    pub(super) parameters: usize,
    pub(super) evidence: Vec<(&'static str, usize)>,
}

/// `detector`'s finding for a class of joined occurrences, unless it has
/// fewer than two or repeats by intent; `message` gets the occurrence count.
pub(super) fn joined_finding(
    detector: &'static str,
    files: &[TokenizedFile],
    occurrences: &[CloneOccurrence],
    report: JoinedReport,
    message: impl FnOnce(usize) -> String,
) -> Option<Finding> {
    let representative = *occurrences.first()?;
    let tokens = &files[representative.file].tokens;
    let clone = CloneClass {
        token_hash: parameterized_hash(&tokens[representative.start..representative.end]),
        token_count: report.matched,
        parameters: report.parameters,
        occurrences: occurrences.iter().copied().collect(),
    };
    if clone.occurrences.len() < 2 || is_intended_repetition(files, &clone) {
        return None;
    }
    let finding = auditor_core::finding!(
        detector,
        "structural",
        report.title,
        message(clone.occurrences.len()),
        Severity::Low,
        Confidence::Medium,
        &files[representative.file].path,
        Some(tokens.get(representative.start)?.start_line),
    )
    .with_recommendation(report.recommendation);
    let finding = report
        .evidence
        .into_iter()
        .fold(finding, |finding, (key, value)| {
            finding.with_evidence(key, value)
        });
    Some(with_clone_identity(finding, files, &clone, report.anchor))
}

fn gapped_finding(files: &[TokenizedFile], class: GappedClass) -> Option<Finding> {
    let report = JoinedReport {
        title: "Near-duplicate source regions differ by short edits",
        recommendation: "Consolidate the shared behavior only when the edits are parameters of one concept, not diverging requirements.",
        anchor: "near-clone",
        matched: class.matched,
        parameters: class.parameters,
        evidence: vec![
            ("matched_tokens", class.matched),
            ("similarity_percent", class.similarity),
            ("edits", class.edits),
        ],
    };
    joined_finding(
        "near_duplicate_detection",
        files,
        &class.occurrences,
        report,
        |count| {
            format!(
            "{count} regions agree on at least {} normalized tokens ({}% or more of each pair), apart from up to {} short edit(s).",
            class.matched, class.similarity, class.edits
        )
        },
    )
}

/// An occurrence label's file and its (line, column) start and end.
type LabelledSpan<'a> = (&'a str, (usize, usize), (usize, usize));

/// Parses one occurrence label, `path:line:column-line:column`.
fn labelled_span(label: &str) -> Option<LabelledSpan<'_>> {
    let mut parts = label.rsplitn(4, ':');
    let end_column = parts.next()?.parse().ok()?;
    let (start_column, end_line) = parts.next()?.split_once('-')?;
    let start_line = parts.next()?.parse().ok()?;
    let path = parts.next()?;
    Some((
        path,
        (start_line, start_column.parse().ok()?),
        (end_line.parse().ok()?, end_column),
    ))
}

fn labelled_spans(finding: &Finding) -> Vec<LabelledSpan<'_>> {
    match finding.evidence.get("occurrences") {
        Some(auditor_core::EvidenceValue::StringList(labels)) => labels
            .iter()
            .filter_map(|label| labelled_span(label))
            .collect(),
        _ => Vec::new(),
    }
}

/// Drops clone findings another duplicate detector already states: each
/// exact clone whose every occurrence lies inside an occurrence of one
/// reported near-duplicate (which states the wider region), and each
/// equivalent duplicate whose every function overlaps an occurrence of one
/// reported exact or near-duplicate. Only findings the scan reports take
/// part, so a scan that does not run the wider detector keeps them all.
pub(crate) fn drop_superseded_clones(findings: &mut Vec<Finding>) {
    drop_covered(
        findings,
        &[DETECTOR],
        crate::bloat::SOURCE_DUPLICATE_DETECTOR,
        |(from, to), (start, end)| from <= start && end <= to,
    );
    drop_covered(
        findings,
        &[DETECTOR, crate::bloat::SOURCE_DUPLICATE_DETECTOR],
        super::flow::DETECTOR,
        |(from, to), (start, end)| from < end && start < to,
    );
}

type Span = ((usize, usize), (usize, usize));

/// Drops each `covered` finding whose every occurrence `relates` to an
/// occurrence of one finding from `covering`.
fn drop_covered(
    findings: &mut Vec<Finding>,
    covering: &[&str],
    covered: &str,
    relates: impl Fn(Span, Span) -> bool,
) {
    let wider = findings
        .iter()
        .filter(|finding| covering.contains(&finding.detector.as_str()))
        .map(|finding| {
            labelled_spans(finding)
                .into_iter()
                .map(|(path, start, end)| (path.to_string(), start, end))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    if wider.is_empty() {
        return;
    }
    findings.retain(|finding| {
        let spans = labelled_spans(finding);
        finding.detector != covered
            || spans.is_empty()
            || !wider.iter().any(|class| {
                spans.iter().all(|(path, start, end)| {
                    class.iter().any(|(outer, from, to)| {
                        outer == path && relates((*from, *to), (*start, *end))
                    })
                })
            })
    });
}
