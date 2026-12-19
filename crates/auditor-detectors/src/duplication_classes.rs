//! What the clone detectors that join matched pairs into classes share: the
//! union-find over pairs, the finding for a joined class, and the pass that
//! drops a clone finding a wider duplicate detector already states.

use super::*;

pub(super) fn find_root(roots: &mut [usize], mut index: usize) -> usize {
    while roots[index] != index {
        roots[index] = roots[roots[index]];
        index = roots[index];
    }
    index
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
        &[super::gapped::DETECTOR],
        crate::bloat::SOURCE_DUPLICATE_DETECTOR,
        |(from, to), (start, end)| from <= start && end <= to,
    );
    drop_covered(
        findings,
        &[
            super::gapped::DETECTOR,
            crate::bloat::SOURCE_DUPLICATE_DETECTOR,
        ],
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
