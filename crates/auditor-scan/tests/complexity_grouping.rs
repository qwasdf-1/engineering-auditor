//! `--group-complexity` over a real scan: the option, the config key, and
//! inline suppressions of one member metric.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

use auditor_detectors::{
    AnalysisMethod, AnalysisRequest, NoGraphProvider, ScanProfile, ScanScope,
    SourceDiscoveryOptions,
};
use auditor_report::{validate_report_json, AuditReport, ColorMode, NoReviewArtifactLoader};
use auditor_scan::{run_scan, ScanFormat, ScanRequest};

/// One function over six complexity budgets (and a magic-literal cluster,
/// which is not a member and stays as it is). `above` lands on the line
/// before the function.
fn source(above: &str) -> String {
    let mut lines = vec![
        above.to_string(),
        "pub fn route(a: i32, b: i32, c: i32) -> i32 {".to_string(),
    ];
    lines.push("    let mut total = 0;".to_string());
    for depth in 0..7 {
        let indent = "    ".repeat(depth + 1);
        lines.push(format!("{indent}if a > {depth} {{"));
        lines.push(format!("{indent}    total += {depth};"));
    }
    for depth in (0..7).rev() {
        lines.push(format!("{}}}", "    ".repeat(depth + 1)));
    }
    for value in 0..14 {
        lines.push(format!(
            "    if b == {value} {{ total += c; }} else if c == {value} {{ total -= b; }}"
        ));
    }
    lines.push("    total".to_string());
    lines.push("}".to_string());
    lines.join("\n") + "\n"
}

fn scan(source: &str, config: Option<&str>, group_complexity: bool) -> AuditReport {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ea-grouping-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), source).unwrap();
    if let Some(config) = config {
        std::fs::write(root.join("auditor.toml"), config).unwrap();
    }
    let result = run_scan(
        ScanRequest {
            repo_root: root.clone(),
            analysis: AnalysisRequest {
                discovery: SourceDiscoveryOptions {
                    include_references: false,
                    method: AnalysisMethod::Auto,
                },
                profile: ScanProfile::Full,
                scope: ScanScope::All,
                repository_map_output: None,
                excluded_paths: BTreeSet::new(),
                history_root: None,
            },
            external_inputs: Vec::new(),
            baseline: None,
            format: ScanFormat::Json,
            output: None,
            color: ColorMode::Plain,
            summary_only: false,
            review_loader: Box::new(NoReviewArtifactLoader),
            group_complexity,
        },
        &NoGraphProvider,
    )
    .unwrap();
    validate_report_json(&result.rendered).unwrap();
    std::fs::remove_dir_all(root).unwrap();
    result.report
}

fn members(report: &AuditReport) -> Vec<String> {
    let groups = report
        .findings
        .iter()
        .filter(|finding| finding.detector == "complex_function")
        .collect::<Vec<_>>();
    assert_eq!(groups.len(), 1, "one group for `route`");
    groups[0]
        .members
        .iter()
        .map(|member| member.detector.clone())
        .collect()
}

#[test]
fn the_option_groups_the_function_metrics_into_one_finding() {
    let plain = scan(&source(""), None, false);
    assert!(plain.finding_grouping.is_none());
    let grouped = scan(&source(""), None, true);
    assert_eq!(members(&grouped).len(), 6);
    assert!(grouped
        .findings
        .iter()
        .any(|finding| finding.detector == "magic_literal_cluster"));
    assert_eq!(grouped.findings.len(), plain.findings.len() - 5);
}

#[test]
fn the_config_key_turns_grouping_on() {
    let grouped = scan(&source(""), Some("[grouping]\ncomplexity = true\n"), false);
    assert_eq!(members(&grouped).len(), 6);
}

#[test]
fn a_suppressed_metric_stays_out_of_the_group() {
    let grouped = scan(
        &source("// auditor-ignore[npath_complexity]: generated dispatch table"),
        None,
        true,
    );
    let members = members(&grouped);
    assert_eq!(members.len(), 5);
    assert!(!members.contains(&"npath_complexity".to_string()));
    assert!(grouped
        .suppressed_findings
        .iter()
        .any(|suppressed| suppressed.detector == "npath_complexity"));
}

mod patch_checks {
    use auditor_scan::{PatchChecker, PatchVerdict};

    use super::*;

    struct Fixture {
        root: std::path::PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "ea-grouping-patch-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(root.join("src")).unwrap();
            std::fs::write(root.join("src/lib.rs"), source("")).unwrap();
            Self { root }
        }

        fn checker(&self) -> PatchChecker<'static> {
            PatchChecker::new(
                &self.root,
                AnalysisRequest {
                    discovery: SourceDiscoveryOptions {
                        include_references: false,
                        method: AnalysisMethod::Auto,
                    },
                    profile: ScanProfile::Full,
                    scope: ScanScope::All,
                    repository_map_output: None,
                    excluded_paths: BTreeSet::new(),
                    history_root: None,
                },
                &NoGraphProvider,
                None,
            )
            .unwrap()
            .with_complexity_grouping(true)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// A diff replacing all of `src/lib.rs` with `new`.
    fn replace(new: &str) -> String {
        let old = source("");
        let (old, new) = (
            old.lines().collect::<Vec<_>>(),
            new.lines().collect::<Vec<_>>(),
        );
        let mut diff = format!(
            "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n",
            old.len(),
            new.len()
        );
        for line in old {
            diff.push_str(&format!("-{line}\n"));
        }
        for line in new {
            diff.push_str(&format!("+{line}\n"));
        }
        diff
    }

    fn group_of(report: &AuditReport) -> &auditor_core::Finding {
        report
            .findings
            .iter()
            .find(|finding| finding.detector == "complex_function")
            .unwrap()
    }

    #[test]
    fn a_grouped_finding_and_a_member_can_both_be_cited() {
        let fixture = Fixture::new();
        let report = scan(&source(""), None, true);
        let group = group_of(&report);
        let cited = [group.id.clone(), group.members[0].id.clone()];
        let check = fixture.checker().check(
            &replace("\npub fn route(a: i32, b: i32, c: i32) -> i32 {\n    a + b + c\n}"),
            &cited,
        );
        assert_eq!(check.verdict, PatchVerdict::Verified, "{check:?}");
        assert_eq!(
            check.resolved_findings.iter().collect::<BTreeSet<_>>(),
            cited.iter().collect::<BTreeSet<_>>()
        );
    }

    #[test]
    fn added_findings_name_the_new_metrics_not_the_group() {
        let fixture = Fixture::new();
        let report = scan(&source(""), None, true);
        let cluster = report
            .findings
            .iter()
            .find(|finding| finding.detector == "magic_literal_cluster")
            .unwrap()
            .id
            .clone();
        let second = source("").replace("pub fn route", "pub fn second");
        let check = fixture
            .checker()
            .check(&replace(&format!("{}\n{second}", source(""))), &[cluster]);
        assert_eq!(check.verdict, PatchVerdict::Refuted, "{check:?}");
        let added = check
            .added_findings
            .iter()
            .map(|finding| finding.detector.as_str())
            .collect::<BTreeSet<_>>();
        assert!(added.contains("cognitive_complexity"), "{added:?}");
        assert!(!added.contains("complex_function"), "{added:?}");
    }
}
