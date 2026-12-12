//! Loads a saved report back into an [`AuditReport`] that `finalize` and
//! `to_json` turn into the same bytes, so a report can be rewritten (grouped
//! or ungrouped) without rescanning. The digest parser supplies the renderer
//! fields; this adds what it stubs: detector contracts, capability
//! executions, and the file catalog. The evidence graph, coverage, and
//! contract digest are derived again by `finalize`.

use serde_json::{Map, Value};

use auditor_core::{
    AnalysisFile, CapabilityExecution, CapabilityExecutionStatus, DetectorContract,
    LanguageCapability, Severity,
};

use crate::{parse_report_for_digest, validate_report_json, AuditReport};

/// A validated saved report, whole.
pub fn parse_report(report_json: &str) -> Result<AuditReport, String> {
    validate_report_json(report_json)?;
    let mut report = parse_report_for_digest(report_json)?;
    let value: Value = serde_json::from_str(report_json)
        .map_err(|error| format!("invalid report JSON: {error}"))?;
    let object = value.as_object().ok_or("report must be an object")?;
    report.detectors = array(object, "detectors")?
        .iter()
        .map(detector)
        .collect::<Result<_, _>>()?;
    report.capability_executions = array(object, "capability_executions")?
        .iter()
        .map(execution)
        .collect::<Result<_, _>>()?;
    report.files = array(object, "files")?
        .iter()
        .map(file)
        .collect::<Result<_, _>>()?;
    Ok(report)
}

fn detector(value: &Value) -> Result<DetectorContract, String> {
    let object = value
        .as_object()
        .ok_or("detector contract must be an object")?;
    Ok(DetectorContract {
        id: text(object, "id")?,
        category: text(object, "category")?,
        default_severity: severity(&text(object, "default_severity")?)?,
        profile: text(object, "profile")?,
        maturity: text(object, "maturity")?,
        layer: text(object, "layer")?,
        emission_roles: texts(object, "emission_roles")?,
        context_roles: texts(object, "context_roles")?,
        language_support: array(object, "language_support")?
            .iter()
            .map(|claim| {
                let claim = claim
                    .as_object()
                    .ok_or("language claim must be an object")?;
                Ok(LanguageCapability {
                    language: text(claim, "language")?,
                    mode: text(claim, "mode")?,
                    limitation: optional_text(claim, "limitation")?,
                })
            })
            .collect::<Result<_, String>>()?,
        finding_count: count(object, "finding_count")?,
    })
}

fn execution(value: &Value) -> Result<CapabilityExecution, String> {
    let object = value
        .as_object()
        .ok_or("capability execution must be an object")?;
    Ok(CapabilityExecution {
        detector_id: text(object, "detector_id")?,
        layer: text(object, "layer")?,
        status: match text(object, "status")?.as_str() {
            "executed" => CapabilityExecutionStatus::Executed,
            "not_applicable" => CapabilityExecutionStatus::NotApplicable,
            "unsupported" => CapabilityExecutionStatus::Unsupported,
            "missing_input" => CapabilityExecutionStatus::MissingInput,
            "unavailable" => CapabilityExecutionStatus::Unavailable,
            other => return Err(format!("unknown capability execution status `{other}`")),
        },
        eligible_files: count(object, "eligible_files")?,
        analyzed_files: count(object, "analyzed_files")?,
        unsupported_files: count(object, "unsupported_files")?,
        not_applicable_files: count(object, "not_applicable_files")?,
        required_inputs: texts(object, "required_inputs")?,
        missing_inputs: texts(object, "missing_inputs")?,
        limitations: texts(object, "limitations")?,
        failure_reason: optional_text(object, "failure_reason")?,
    })
}

fn file(value: &Value) -> Result<AnalysisFile, String> {
    let object = value.as_object().ok_or("file entry must be an object")?;
    Ok(AnalysisFile {
        path: text(object, "path")?,
        language: text(object, "language")?,
        catalog_language: text(object, "catalog_language")?,
        bytes: object
            .get("bytes")
            .and_then(Value::as_u64)
            .ok_or("file entry requires integer bytes")?,
        source_role: text(object, "source_role")?,
        analysis_method: text(object, "analysis_method")?,
        extractor_version: u32::try_from(count(object, "extractor_version")?)
            .map_err(|_| "file extractor_version is out of range".to_string())?,
        syntax: optional_text(object, "syntax")?,
    })
}

fn severity(value: &str) -> Result<Severity, String> {
    Ok(match value {
        "advisory" => Severity::Advisory,
        "low" => Severity::Low,
        "medium" => Severity::Medium,
        "high" => Severity::High,
        "critical" => Severity::Critical,
        other => return Err(format!("unknown severity `{other}`")),
    })
}

fn array<'a>(object: &'a Map<String, Value>, field: &str) -> Result<&'a Vec<Value>, String> {
    object
        .get(field)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("report requires {field} array"))
}

fn text(object: &Map<String, Value>, field: &str) -> Result<String, String> {
    object
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("object requires string {field}"))
}

fn optional_text(object: &Map<String, Value>, field: &str) -> Result<Option<String>, String> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("{field} must be a string or null")),
    }
}

fn texts(object: &Map<String, Value>, field: &str) -> Result<Vec<String>, String> {
    array(object, field)?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("{field} entries must be strings"))
        })
        .collect()
}

fn count(object: &Map<String, Value>, field: &str) -> Result<usize, String> {
    object
        .get(field)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| format!("object requires nonnegative integer {field}"))
}
