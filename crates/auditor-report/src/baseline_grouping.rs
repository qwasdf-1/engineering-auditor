//! Baseline matching that sees through grouped findings.
//!
//! A baseline is matched against every reported finding and every member of
//! a grouped one. A grouped finding is accepted when its own ID matches or
//! when every one of its members does; a group with any unaccepted member is
//! new. So a baseline made without `--group-complexity` keeps working when a
//! scan turns grouping on, and `baseline rekey` turns it into a grouped one.

use std::collections::BTreeMap;

use auditor_core::Finding;

use crate::baseline::rekey_compatible;
use crate::{
    match_baseline, ungroup, AuditReport, BaselineDocument, BaselineEntry, BaselineMatch,
    CarriedFinding, CarryPass, MatchSubject, COMPLEX_FUNCTION,
};

const INCOMPATIBLE: &str = "baseline identity is incompatible with the current analysis contract";

/// Matches `report` against `baseline`. The baseline's identity must equal
/// the report's, or, for a grouped report, the identity the report has
/// ungrouped.
pub fn match_report_baseline(
    baseline: &BaselineDocument,
    report: &AuditReport,
) -> Result<BaselineMatch, String> {
    if baseline.identity() != report.identity() && !fits_ungrouped(baseline, report) {
        let grouped_baseline = baseline
            .entries
            .iter()
            .any(|entry| entry.detector == COMPLEX_FUNCTION);
        let hint = if report.finding_grouping.is_none() && grouped_baseline {
            "; the baseline was made from a grouped report, so scan with --group-complexity"
        } else if rekey_compatible(&baseline.identity(), &report.identity()) {
            "; only the detector contract changed, so `auditor baseline rekey` can rebind it"
        } else {
            ""
        };
        return Err(format!("{INCOMPATIBLE}{hint}"));
    }
    Ok(lift(baseline, &report.findings).matched)
}

fn fits_ungrouped(baseline: &BaselineDocument, report: &AuditReport) -> bool {
    if report.finding_grouping.is_none() {
        return false;
    }
    let mut plain = report.clone();
    if ungroup(&mut plain).is_err() {
        return false;
    }
    plain.finalize();
    baseline.identity() == plain.identity()
}

pub(crate) struct Lifted {
    /// The match in terms of reported findings: members never appear.
    pub matched: BaselineMatch,
    /// Grouped findings accepted through their members, with the baseline
    /// IDs of those members.
    pub through_members: BTreeMap<String, Vec<String>>,
}

pub(crate) fn lift(baseline: &BaselineDocument, findings: &[Finding]) -> Lifted {
    let accepted = baseline
        .entries
        .iter()
        .map(BaselineEntry::match_subject)
        .collect::<Vec<_>>();
    let current = findings
        .iter()
        .flat_map(|finding| std::iter::once(finding).chain(&finding.members))
        .map(subject)
        .collect::<Vec<_>>();
    let raw = match_baseline(&accepted, &current);
    // Current ID -> (baseline ID, carry pass when not an exact match).
    let mut source: BTreeMap<&str, (&str, Option<CarryPass>)> = raw
        .unchanged
        .iter()
        .map(|id| (id.as_str(), (id.as_str(), None)))
        .collect();
    for carried in &raw.carried {
        source.insert(
            &carried.current_id,
            (&carried.baseline_id, Some(carried.pass)),
        );
    }
    let mut matched = BaselineMatch {
        resolved: raw.resolved.clone(),
        ..BaselineMatch::default()
    };
    let mut through_members = BTreeMap::new();
    for finding in findings {
        let sources = match source.get(finding.id.as_str()) {
            Some(own) => vec![*own],
            None if finding.members.is_empty() => Vec::new(),
            None => finding
                .members
                .iter()
                .map(|member| source.get(member.id.as_str()).copied())
                .collect::<Option<Vec<_>>>()
                .inspect(|sources| {
                    through_members.insert(
                        finding.id.clone(),
                        sources.iter().map(|(id, _)| id.to_string()).collect(),
                    );
                })
                .unwrap_or_default(),
        };
        if sources.is_empty() {
            matched.new.insert(finding.id.clone());
            continue;
        }
        match sources
            .iter()
            .find_map(|(id, pass)| pass.map(|pass| (*id, pass)))
        {
            None => {
                matched.unchanged.insert(finding.id.clone());
            }
            Some((baseline_id, pass)) => matched.carried.push(CarriedFinding {
                baseline_id: baseline_id.to_string(),
                current_id: finding.id.clone(),
                pass,
            }),
        }
    }
    Lifted {
        matched,
        through_members,
    }
}

fn subject(finding: &Finding) -> MatchSubject<'_> {
    MatchSubject {
        id: &finding.id,
        detector: &finding.detector,
        title: &finding.title,
        path: finding.primary_path(),
        message: &finding.message,
        identity: &finding.identity,
    }
}
