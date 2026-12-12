//! `auditor report group|ungroup`: rewrites a saved report between the
//! ungrouped form and the `--group-complexity` form without rescanning. The
//! grouped form keeps every member finding whole, so `ungroup` restores the
//! original report byte for byte.

use std::path::PathBuf;

use auditor_report::{group_complexity, parse_report, ungroup, validate_report_json};

use crate::arg_cursor::ArgCursor;

pub(crate) fn run_report(args: &[String]) -> Result<String, String> {
    let rewrite: fn(&mut auditor_report::AuditReport) -> Result<(), String> =
        match args.first().map(String::as_str) {
            Some("group") => group_complexity,
            Some("ungroup") => ungroup,
            Some(other) => return Err(format!("unknown report command `{other}`")),
            None => return Err("report command requires `group` or `ungroup`".to_string()),
        };
    let (mut input, mut output) = (None, None);
    let mut cursor = ArgCursor::new(&args[1..]);
    while let Some(argument) = cursor.next() {
        match argument {
            "--report" => input = Some(PathBuf::from(cursor.required(argument)?)),
            "--output" => output = Some(PathBuf::from(cursor.required(argument)?)),
            other => return Err(format!("unknown report argument `{other}`")),
        }
    }
    let input = input.ok_or("report group and ungroup require --report")?;
    let text = std::fs::read_to_string(&input)
        .map_err(|error| format!("failed to read report {}: {error}", input.display()))?;
    let mut report = parse_report(&text)?;
    rewrite(&mut report)?;
    report.finalize();
    let rendered = report.to_json();
    validate_report_json(&rendered)?;
    match output {
        Some(path) => {
            auditor_scan::atomic_write(&path, &rendered)?;
            Ok(String::new())
        }
        None => Ok(rendered),
    }
}
