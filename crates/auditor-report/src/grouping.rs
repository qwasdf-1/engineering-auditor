//! Opt-in grouping of per-function complexity metrics (`--group-complexity`).
//!
//! Findings from the member detectors that share a file and a symbol anchor
//! become one `complex_function` finding. The grouped finding keeps its members
//! whole, so [`ungroup`] restores the report exactly. A symbol whose anchor
//! names several overloads (one detector firing twice) is split by the scan's
//! ordinal, so overloads are never merged.

use std::collections::BTreeMap;

use auditor_core::{
    CapabilityExecution, CapabilityExecutionStatus, DetectorContract, EvidenceValue, Finding,
    LanguageCapability, Severity, IDENTITY_ANCHOR_KEY, IDENTITY_ORDINAL_KEY,
};

use crate::AuditReport;

/// The `finding_grouping` value of a report grouped by [`group_complexity`].
pub const COMPLEXITY_GROUPING: &str = "complexity_v1";
/// The detector a grouped finding is reported under.
pub const COMPLEX_FUNCTION: &str = "complex_function";
/// The per-function metrics that are grouped, in the order a grouped
/// finding's message lists them.
pub const COMPLEXITY_MEMBERS: [&str; 8] = [
    "cognitive_complexity",
    "function_complexity",
    "npath_complexity",
    "excessive_nesting_depth",
    "halstead_information_density",
    "too_many_locals",
    "too_many_statements",
    "too_many_returns",
];
const TITLE: &str = "Function exceeds complexity budgets";
const LAYER: &str = "L2";

/// Replaces each symbol's member findings with one `complex_function`
/// finding and adds that detector's contract and execution. The caller
/// finalizes the report afterwards.
pub fn group_complexity(report: &mut AuditReport) -> Result<(), String> {
    if report.finding_grouping.is_some() {
        return Err("the report is already grouped".to_string());
    }
    if report
        .detectors
        .iter()
        .any(|detector| detector.id == COMPLEX_FUNCTION)
    {
        return Err(format!(
            "the report already has a `{COMPLEX_FUNCTION}` detector"
        ));
    }
    let mut symbols: BTreeMap<(String, String), Vec<Finding>> = BTreeMap::new();
    let mut findings = Vec::new();
    for finding in std::mem::take(&mut report.findings) {
        match symbol_key(&finding) {
            Some(key) => symbols.entry(key).or_default().push(finding),
            None => findings.push(finding),
        }
    }
    for members in symbols.into_values() {
        findings.extend(split_overloads(members).into_iter().map(grouped_finding));
    }
    report.findings = findings;
    report
        .capability_executions
        .push(execution(&report.capability_executions));
    report.detectors.push(contract(&report.detectors));
    report.finding_grouping = Some(COMPLEXITY_GROUPING.to_string());
    Ok(())
}

/// Restores the findings [`group_complexity`] grouped and removes the
/// `complex_function` detector. The caller finalizes the report afterwards.
pub fn ungroup(report: &mut AuditReport) -> Result<(), String> {
    if report.finding_grouping.as_deref() != Some(COMPLEXITY_GROUPING) {
        return Err("the report is not grouped".to_string());
    }
    report.findings = std::mem::take(&mut report.findings)
        .into_iter()
        .flat_map(|finding| {
            if finding.detector == COMPLEX_FUNCTION {
                finding.members
            } else {
                vec![finding]
            }
        })
        .collect();
    report
        .detectors
        .retain(|detector| detector.id != COMPLEX_FUNCTION);
    report
        .capability_executions
        .retain(|execution| execution.detector_id != COMPLEX_FUNCTION);
    report.finding_grouping = None;
    Ok(())
}

fn symbol_key(finding: &Finding) -> Option<(String, String)> {
    let anchor = finding.identity.get(IDENTITY_ANCHOR_KEY)?;
    (COMPLEXITY_MEMBERS.contains(&finding.detector.as_str()) && anchor.starts_with("symbol:"))
        .then(|| (finding.primary_path().to_string(), anchor.clone()))
}

/// One group per symbol, unless a detector fired more than once on the
/// anchor: then one group per ordinal (findings without one form their own).
fn split_overloads(members: Vec<Finding>) -> Vec<Vec<Finding>> {
    let mut detectors = members
        .iter()
        .map(|member| &member.detector)
        .collect::<Vec<_>>();
    detectors.sort();
    detectors.dedup();
    if detectors.len() == members.len() {
        return vec![members];
    }
    let mut overloads: BTreeMap<Option<String>, Vec<Finding>> = BTreeMap::new();
    for member in members {
        let ordinal = member.identity.get(IDENTITY_ORDINAL_KEY).cloned();
        overloads.entry(ordinal).or_default().push(member);
    }
    overloads.into_values().collect()
}

fn grouped_finding(mut members: Vec<Finding>) -> Finding {
    members.sort_by_key(|member| {
        COMPLEXITY_MEMBERS
            .iter()
            .position(|detector| *detector == member.detector)
    });
    let first = members
        .iter()
        .min_by_key(|member| member.primary_line())
        .expect("a group has a member");
    let function = match first.evidence.get("function") {
        Some(EvidenceValue::String(name)) => name.clone(),
        _ => first.identity[IDENTITY_ANCHOR_KEY]
            .trim_start_matches("symbol:")
            .to_string(),
    };
    let metrics = members.iter().map(metric).collect::<Vec<_>>();
    let budgets = if members.len() == 1 {
        "budget"
    } else {
        "budgets"
    };
    let mut builder = Finding::builder(COMPLEX_FUNCTION, TITLE)
        .category("structural")
        .message(format!(
            "Function `{function}` exceeds {} complexity {budgets}: {}.",
            members.len(),
            metrics.join(", ")
        ))
        .recommendation(
            "Split the function along its separate responsibilities; each member finding shows a budget it exceeds.",
        )
        .severity(members.iter().map(|member| member.severity).max().unwrap_or(Severity::Low))
        .confidence(members.iter().map(|member| member.confidence).max().unwrap_or(first.confidence))
        .at(first.primary_path(), first.primary_line())
        .evidence("function", function)
        .evidence(
            "detectors",
            members.iter().map(|member| member.detector.clone()).collect::<Vec<_>>(),
        )
        .evidence(
            "member_ids",
            members.iter().map(|member| member.id.clone()).collect::<Vec<_>>(),
        )
        .identity(IDENTITY_ANCHOR_KEY, first.identity[IDENTITY_ANCHOR_KEY].clone())
        .provenance(first.provenance.clone());
    if let Some(ordinal) = shared_ordinal(&members) {
        builder = builder.identity(IDENTITY_ORDINAL_KEY, ordinal);
    }
    let mut grouped = builder.build();
    // What the group's severity was before any member's was recalibrated.
    grouped.previous_severity = members
        .iter()
        .map(|member| member.previous_severity.unwrap_or(member.severity))
        .max()
        .filter(|previous| *previous != grouped.severity);
    grouped.members = members;
    grouped
}

/// The ordinal an overload's group was split on, if every member carries it.
fn shared_ordinal(members: &[Finding]) -> Option<String> {
    let ordinal = members[0].identity.get(IDENTITY_ORDINAL_KEY)?;
    members
        .iter()
        .all(|member| member.identity.get(IDENTITY_ORDINAL_KEY) == Some(ordinal))
        .then(|| ordinal.clone())
}

/// Per member detector: the evidence key holding its value, its label, and
/// whether the label goes before the value.
const METRICS: [(&str, &str, &str, bool); 8] = [
    (
        "cognitive_complexity",
        "cognitive_complexity",
        "cognitive complexity",
        true,
    ),
    ("function_complexity", "branch_count", "branches", false),
    ("npath_complexity", "npath", "NPath", true),
    (
        "excessive_nesting_depth",
        "max_depth",
        "nesting depth",
        true,
    ),
    (
        "halstead_information_density",
        "halstead_volume",
        "Halstead volume",
        true,
    ),
    ("too_many_locals", "local_count", "locals", false),
    (
        "too_many_statements",
        "statement_count",
        "statements",
        false,
    ),
    ("too_many_returns", "return_count", "returns", false),
];

fn metric(member: &Finding) -> String {
    let Some((_, key, label, before)) = METRICS
        .iter()
        .find(|(detector, ..)| *detector == member.detector)
    else {
        return member.detector.clone();
    };
    let value = match member.evidence.get(*key) {
        Some(EvidenceValue::Integer(value)) => value.to_string(),
        Some(EvidenceValue::Float(value)) => format!("{value:.0}"),
        _ => return member.detector.clone(),
    };
    if *before {
        format!("{label} {value}")
    } else {
        format!("{value} {label}")
    }
}

/// The members' contracts merged: the union of their roles, and for each
/// language the strongest mode any member claims.
fn contract(detectors: &[DetectorContract]) -> DetectorContract {
    let members = detectors
        .iter()
        .filter(|detector| COMPLEXITY_MEMBERS.contains(&detector.id.as_str()))
        .collect::<Vec<_>>();
    let union = |roles: fn(&DetectorContract) -> &Vec<String>| {
        members
            .iter()
            .flat_map(|member| roles(member))
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    };
    let mut languages: BTreeMap<String, LanguageCapability> = BTreeMap::new();
    for claim in members.iter().flat_map(|member| &member.language_support) {
        let stronger = languages
            .get(&claim.language)
            .is_none_or(|held| mode_rank(&claim.mode) > mode_rank(&held.mode));
        if stronger {
            languages.insert(claim.language.clone(), claim.clone());
        }
    }
    DetectorContract {
        id: COMPLEX_FUNCTION.to_string(),
        category: "structural".to_string(),
        default_severity: Severity::Medium,
        profile: if members.iter().any(|member| member.profile == "gating") {
            "gating"
        } else {
            "full"
        }
        .to_string(),
        maturity: "v0".to_string(),
        layer: LAYER.to_string(),
        emission_roles: union(|member| &member.emission_roles),
        context_roles: union(|member| &member.context_roles),
        language_support: languages.into_values().collect(),
        finding_count: 0,
    }
}

fn mode_rank(mode: &str) -> u8 {
    match mode {
        "semantic" => 4,
        "partial" => 3,
        "exact_lexical" => 2,
        "unsupported" => 1,
        _ => 0,
    }
}

/// The execution of the member that analyzed the most files, under the
/// grouped detector's name; not applicable when no member ran.
fn execution(executions: &[CapabilityExecution]) -> CapabilityExecution {
    executions
        .iter()
        .filter(|execution| COMPLEXITY_MEMBERS.contains(&execution.detector_id.as_str()))
        .max_by_key(|execution| {
            (
                execution.status == CapabilityExecutionStatus::Executed,
                execution.analyzed_files,
            )
        })
        .map(|execution| CapabilityExecution {
            detector_id: COMPLEX_FUNCTION.to_string(),
            layer: LAYER.to_string(),
            ..execution.clone()
        })
        .unwrap_or_else(|| CapabilityExecution {
            detector_id: COMPLEX_FUNCTION.to_string(),
            layer: LAYER.to_string(),
            status: CapabilityExecutionStatus::NotApplicable,
            eligible_files: 0,
            analyzed_files: 0,
            unsupported_files: 0,
            not_applicable_files: 0,
            required_inputs: Vec::new(),
            missing_inputs: Vec::new(),
            limitations: Vec::new(),
            failure_reason: None,
        })
}

#[cfg(test)]
#[path = "grouping_tests.rs"]
mod tests;
