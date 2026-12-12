//! Severity policy v2 and, for one release, what v1 said.
//!
//! v2: high is a likely defect or security exposure at the cited line;
//! medium is a cost you can point to; low is style, a budget just exceeded,
//! or a finding whose weight depends on context. Budget metrics are low just
//! over their budget and medium at twice it or more.

use auditor_core::{EvidenceValue, Finding, Severity};

/// The report's `severity_policy` value.
pub const SEVERITY_POLICY: &str = "v2";

/// Detectors whose severity v2 changed, with the severity v1 gave them;
/// `large_file` is resolved from its tier.
const FIXED_V1: [(&str, Severity); 11] = [
    ("todo_unimplemented_in_production", Severity::High),
    ("exit_in_production", Severity::High),
    ("go_log_fatal", Severity::High),
    ("network_call_without_timeout", Severity::High),
    ("function_local_import", Severity::Medium),
    ("excessive_nesting_depth", Severity::Medium),
    ("too_many_parameters", Severity::Medium),
    ("too_many_returns", Severity::Medium),
    ("too_many_locals", Severity::Medium),
    ("too_many_statements", Severity::Medium),
    ("class_structure_metrics", Severity::Medium),
];

/// The severity v1 gave `finding`, when it differs from the one it has.
pub(crate) fn previous_severity(finding: &Finding) -> Option<Severity> {
    let v1 = if finding.detector == "large_file" {
        match finding.evidence.get("tier") {
            Some(EvidenceValue::String(tier)) if tier == "violation" => Severity::High,
            _ => Severity::Medium,
        }
    } else {
        FIXED_V1
            .iter()
            .find(|(detector, _)| *detector == finding.detector)?
            .1
    };
    (v1 != finding.severity).then_some(v1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(detector: &str, severity: Severity) -> Finding {
        Finding::builder(detector, "title")
            .severity(severity)
            .at("src/lib.rs", Some(1))
            .build()
    }

    #[test]
    fn changed_detectors_report_their_v1_severity() {
        assert_eq!(
            previous_severity(&finding("todo_unimplemented_in_production", Severity::Low)),
            Some(Severity::High)
        );
        assert_eq!(
            previous_severity(&finding("too_many_returns", Severity::Low)),
            Some(Severity::Medium)
        );
    }

    #[test]
    fn unchanged_severities_report_nothing() {
        assert_eq!(
            previous_severity(&finding("too_many_returns", Severity::Medium)),
            None
        );
        assert_eq!(
            previous_severity(&finding("empty_catch_block", Severity::Medium)),
            None
        );
    }

    #[test]
    fn large_file_tiers_map_to_their_v1_severity() {
        let violation = Finding::builder("large_file", "title")
            .severity(Severity::Medium)
            .at("src/lib.rs", Some(1))
            .evidence("tier", "violation")
            .build();
        assert_eq!(previous_severity(&violation), Some(Severity::High));
        let advisory = Finding::builder("large_file", "title")
            .severity(Severity::Low)
            .at("src/lib.rs", Some(1))
            .evidence("tier", "advisory")
            .build();
        assert_eq!(previous_severity(&advisory), Some(Severity::Medium));
    }
}
