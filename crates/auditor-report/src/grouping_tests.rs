use auditor_core::{
    CapabilityExecution, CapabilityExecutionStatus, Confidence, DetectorContract, Finding,
    FindingProvenance, LanguageCapability, Severity,
};

use super::*;
use crate::{parse_report, validate_report_json, ExternalInput, ExternalInputMetadata, FileReport};

const OTHER: &str = "magic_number";

fn contract(id: &str, profile: &str, rust: &str) -> DetectorContract {
    DetectorContract {
        id: id.to_string(),
        category: "structural".to_string(),
        default_severity: Severity::Medium,
        profile: profile.to_string(),
        maturity: "v0".to_string(),
        layer: "L2".to_string(),
        emission_roles: vec!["production".to_string()],
        context_roles: vec!["production".to_string()],
        language_support: vec![LanguageCapability {
            language: "rust".to_string(),
            mode: rust.to_string(),
            limitation: (rust != "semantic").then(|| "not qualified".to_string()),
        }],
        finding_count: 0,
    }
}

fn executed(id: &str, analyzed: usize) -> CapabilityExecution {
    CapabilityExecution {
        detector_id: id.to_string(),
        layer: "L2".to_string(),
        status: CapabilityExecutionStatus::Executed,
        eligible_files: 2,
        analyzed_files: analyzed,
        unsupported_files: 2 - analyzed,
        not_applicable_files: 0,
        required_inputs: Vec::new(),
        missing_inputs: Vec::new(),
        limitations: Vec::new(),
        failure_reason: None,
    }
}

fn finding(detector: &str, line: usize, anchor: Option<&str>, extra: &[(&str, &str)]) -> Finding {
    let mut builder = Finding::builder(detector.to_string(), "Metric over budget")
        .category("structural")
        .message(format!("{detector} at {line}"))
        .recommendation("Simplify.")
        .severity(if detector == "npath_complexity" {
            Severity::Medium
        } else {
            Severity::Low
        })
        .confidence(Confidence::High)
        .at("src/lib.rs", Some(line))
        .evidence("function", "run")
        .evidence("npath", 480_i64)
        .provenance(FindingProvenance {
            language: "rust".to_string(),
            source_role: "production".to_string(),
            analysis_method: "ast".to_string(),
            extractor_version: 1,
            origin: "native".to_string(),
            span_precision: "line".to_string(),
        });
    if let Some(anchor) = anchor {
        builder = builder.identity(IDENTITY_ANCHOR_KEY, anchor);
    }
    for (key, value) in extra {
        builder = builder.identity(*key, *value);
    }
    builder.build()
}

fn report(findings: Vec<Finding>) -> AuditReport {
    let mut report = AuditReport::empty("gating", ".");
    report.external_inputs.push(ExternalInput::from_text(
        ExternalInputMetadata::analysis("scan_request", "cli", 1, "complete"),
        "full:auto",
    ));
    let detectors = [
        "cognitive_complexity",
        "npath_complexity",
        "excessive_nesting_depth",
        OTHER,
    ];
    report.set_analysis(
        vec![FileReport {
            path: "src/lib.rs".to_string(),
            language: "rust".to_string(),
            catalog_language: "rust".to_string(),
            bytes: 42,
            source_role: "production".to_string(),
            analysis_method: "ast".to_string(),
            extractor_version: 1,
            syntax: None,
        }],
        detectors
            .iter()
            .map(|id| {
                contract(
                    id,
                    if *id == "npath_complexity" {
                        "full"
                    } else {
                        "gating"
                    },
                    if *id == "npath_complexity" {
                        "unsupported"
                    } else {
                        "semantic"
                    },
                )
            })
            .collect(),
        detectors
            .iter()
            .map(|id| executed(id, if *id == OTHER { 2 } else { 1 }))
            .collect(),
        findings,
        "ast",
    );
    report.finalize();
    report
}

fn sample() -> AuditReport {
    report(vec![
        finding("cognitive_complexity", 10, Some("symbol:run"), &[]),
        finding("npath_complexity", 10, Some("symbol:run"), &[]),
        finding(
            "excessive_nesting_depth",
            14,
            Some("symbol:run"),
            &[("line_content", "fnv1a64:1")],
        ),
        finding("cognitive_complexity", 30, Some("symbol:other"), &[]),
        finding("cognitive_complexity", 50, None, &[]),
        finding(OTHER, 12, Some("symbol:run"), &[]),
    ])
}

fn grouped(mut report: AuditReport) -> AuditReport {
    group_complexity(&mut report).unwrap();
    report.finalize();
    report
}

#[test]
fn members_on_one_symbol_become_one_finding_that_keeps_them() {
    let report = grouped(sample());
    validate_report_json(&report.to_json()).unwrap();
    let groups = report
        .findings
        .iter()
        .filter(|finding| finding.detector == COMPLEX_FUNCTION)
        .collect::<Vec<_>>();
    assert_eq!(groups.len(), 2);
    let run = groups
        .iter()
        .find(|group| group.members.len() == 3)
        .unwrap();
    assert_eq!(run.primary_line(), Some(10));
    assert_eq!(run.severity, Severity::Medium);
    assert_eq!(
        run.identity.get(IDENTITY_ANCHOR_KEY).map(String::as_str),
        Some("symbol:run")
    );
    assert_eq!(
        run.message,
        "Function `run` exceeds 3 complexity budgets: cognitive_complexity, NPath 480, excessive_nesting_depth."
    );
    let other = groups
        .iter()
        .find(|group| group.members.len() == 1)
        .unwrap();
    assert!(other.message.contains("1 complexity budget:"));
    // A member without a symbol anchor and a non-member detector stay as they were.
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.detector == "cognitive_complexity"));
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.detector == OTHER));
    assert_eq!(
        report.finding_grouping.as_deref(),
        Some(COMPLEXITY_GROUPING)
    );
}

#[test]
fn grouped_detector_merges_member_contracts() {
    let report = grouped(sample());
    let contract = report
        .detectors
        .iter()
        .find(|d| d.id == COMPLEX_FUNCTION)
        .unwrap();
    assert_eq!(contract.profile, "gating");
    assert_eq!(contract.language_support[0].mode, "semantic");
    assert_eq!(contract.finding_count, 2);
    let cognitive = report
        .detectors
        .iter()
        .find(|d| d.id == "cognitive_complexity")
        .unwrap();
    assert_eq!(
        cognitive.finding_count, 3,
        "members still count for their own detector"
    );
    let execution = report
        .capability_executions
        .iter()
        .find(|execution| execution.detector_id == COMPLEX_FUNCTION)
        .unwrap();
    assert_eq!(execution.analyzed_files, 1);
}

#[test]
fn grouped_id_ignores_member_set_and_line() {
    let base = grouped(sample());
    let fewer = grouped(report(vec![finding(
        "npath_complexity",
        11,
        Some("symbol:run"),
        &[],
    )]));
    let id = |report: &AuditReport| {
        report
            .findings
            .iter()
            .find(|finding| {
                finding
                    .identity
                    .get(IDENTITY_ANCHOR_KEY)
                    .map(String::as_str)
                    == Some("symbol:run")
                    && finding.detector == COMPLEX_FUNCTION
            })
            .unwrap()
            .id
            .clone()
    };
    assert_eq!(id(&base), id(&fewer));
}

#[test]
fn overloads_split_on_their_ordinal() {
    let report = grouped(report(vec![
        finding(
            "cognitive_complexity",
            10,
            Some("symbol:run"),
            &[("ordinal", "0")],
        ),
        finding(
            "npath_complexity",
            10,
            Some("symbol:run"),
            &[("ordinal", "0")],
        ),
        finding(
            "cognitive_complexity",
            40,
            Some("symbol:run"),
            &[("ordinal", "1")],
        ),
    ]));
    let groups = report
        .findings
        .iter()
        .filter(|f| f.detector == COMPLEX_FUNCTION)
        .collect::<Vec<_>>();
    assert_eq!(groups.len(), 2);
    assert!(groups
        .iter()
        .all(|group| group.identity.contains_key(IDENTITY_ORDINAL_KEY)));
    assert_ne!(groups[0].id, groups[1].id);
}

#[test]
fn ungroup_restores_the_saved_report_byte_for_byte() {
    let original = sample().to_json();
    let mut report = parse_report(&original).unwrap();
    group_complexity(&mut report).unwrap();
    report.finalize();
    let grouped = report.to_json();
    let mut report = parse_report(&grouped).unwrap();
    ungroup(&mut report).unwrap();
    report.finalize();
    assert_eq!(report.to_json(), original);
}

#[test]
fn grouping_twice_or_ungrouping_a_plain_report_is_refused() {
    let mut report = grouped(sample());
    assert!(group_complexity(&mut report).is_err());
    let mut plain = sample();
    assert!(ungroup(&mut plain).is_err());
}

mod baselines {
    use super::*;
    use crate::{match_report_baseline, BaselineDocument};

    fn plain_baseline() -> BaselineDocument {
        BaselineDocument::from_report(&sample(), "accepted").unwrap()
    }

    #[test]
    fn grouped_report_accepts_a_baseline_made_without_grouping() {
        let report = grouped(sample());
        let matched = match_report_baseline(&plain_baseline(), &report).unwrap();
        assert!(matched.new.is_empty());
        assert_eq!(matched.unchanged.len(), report.findings.len());
    }

    #[test]
    fn a_group_with_a_new_member_is_new() {
        let mut findings = sample().findings;
        findings.push(finding("too_many_returns", 10, Some("symbol:run"), &[]));
        let mut report = report(findings);
        report
            .detectors
            .push(contract("too_many_returns", "gating", "semantic"));
        report
            .capability_executions
            .push(executed("too_many_returns", 1));
        report.finalize();
        let baseline = BaselineDocument::from_report(&sample(), "accepted").unwrap();
        // The extra detector changes the contract, so compare through rekey's
        // digest-tolerant path rather than the strict identity check.
        let grouped = grouped(report);
        let lifted = crate::baseline_grouping::lift(&baseline, &grouped.findings);
        let run = grouped
            .findings
            .iter()
            .find(|finding| finding.detector == COMPLEX_FUNCTION && finding.members.len() == 4)
            .unwrap();
        assert!(lifted.matched.new.contains(&run.id));
        assert!(!lifted.through_members.contains_key(&run.id));
    }

    #[test]
    fn plain_report_refuses_a_grouped_baseline_and_says_why() {
        let baseline = BaselineDocument::from_report(&grouped(sample()), "accepted").unwrap();
        let error = match_report_baseline(&baseline, &sample()).unwrap_err();
        assert!(error.contains("--group-complexity"), "{error}");
    }

    #[test]
    fn a_changed_detector_contract_points_to_rekey() {
        let mut report = sample();
        report.detectors[0].default_severity = Severity::Low;
        report.finalize();
        let error = match_report_baseline(&plain_baseline(), &report).unwrap_err();
        assert!(error.contains("baseline rekey"), "{error}");
    }

    #[test]
    fn rekey_turns_member_entries_into_one_group_entry() {
        let report = grouped(sample());
        let (rekeyed, matched) = plain_baseline().rekey(&report.to_json(), true).unwrap();
        assert!(matched.new.is_empty());
        let ids = rekeyed
            .entries
            .iter()
            .map(|entry| entry.id.clone())
            .collect::<Vec<_>>();
        let reported = report
            .findings
            .iter()
            .map(|finding| finding.id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids.len(), reported.len());
        assert!(ids.iter().all(|id| reported.contains(id)));
        let group = rekeyed
            .entries
            .iter()
            .find(|entry| entry.detector == COMPLEX_FUNCTION)
            .unwrap();
        assert_eq!(group.reason, "accepted");
        assert!(match_report_baseline(&rekeyed, &report)
            .unwrap()
            .new
            .is_empty());
    }
}
