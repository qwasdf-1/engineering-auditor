use super::*;

pub(crate) fn class_structure_metrics_findings(index: &StructureIndex) -> Vec<Finding> {
    let mut findings = Vec::new();
    let classes = ClassIndex::of(index);
    let children = classes.child_counts(index);
    for (file_index, symbol_index, class) in &classes.classes {
        let file = &index.files()[*file_index];
        // A Kotlin interface or `expect` class declares an API surface that
        // its implementations carry.
        let declares_only = file.language == Language::Kotlin
            && class.declaration.as_deref().is_some_and(|header| {
                header
                    .split_whitespace()
                    .any(|word| matches!(word, "interface" | "expect"))
            });
        if !file.emittable || class.in_test || declares_only {
            continue;
        }
        let class_owner = *symbol_index as u32;
        let methods = file
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, symbol)| {
                matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method)
                    && symbol.parent == Some(class_owner)
            })
            .collect::<Vec<_>>();
        let method_owners = methods
            .iter()
            .map(|(index, _)| *index as u32)
            .collect::<BTreeSet<_>>();
        let wmc = methods.len()
            + file
                .controls
                .iter()
                .filter(|control| {
                    control
                        .owner
                        .is_some_and(|owner| method_owners.contains(&owner))
                })
                .count();
        let mut owners = method_owners.clone();
        owners.insert(class_owner);
        let cbo = coupled_classes(file, class, &owners, &classes);
        let dit = index.hierarchy().depth((*file_index, *symbol_index));
        let noc = children
            .get(&(*file_index, *symbol_index))
            .copied()
            .unwrap_or_default();
        let Some(severity) = class_severity(wmc, cbo, dit, noc, is_extension_point(class)) else {
            continue;
        };
        let message = format!(
            "Class `{}` exceeds a CK/WMC budget (WMC={wmc}, CBO={cbo}, DIT={dit}, NOC={noc}).",
            class.name
        );
        let mut finding = structural_finding(&CLASS_STRUCTURE, message, file, class.line);
        finding.severity = severity;
        findings.push(
            finding
                .with_evidence("class", class.name.clone())
                .with_evidence("wmc", wmc)
                .with_evidence("cbo", cbo)
                .with_evidence("dit", dit)
                .with_evidence("noc", noc),
        );
    }
    findings
}

/// The class's severity, or `None` when it is within every budget: medium
/// when a metric reaches twice its budget. A method-less leaf deep in a
/// hierarchy (an exception taxonomy) adds no behaviour, so its depth alone is
/// not a design smell; a base built for extension has many children by
/// design.
fn class_severity(
    wmc: usize,
    cbo: usize,
    dit: usize,
    noc: usize,
    extension_point: bool,
) -> Option<Severity> {
    let measured = [
        (wmc, CLASS_WMC_THRESHOLD),
        (cbo, CLASS_CBO_THRESHOLD),
        (if wmc == 0 { 0 } else { dit }, CLASS_DIT_THRESHOLD),
        (if extension_point { 0 } else { noc }, CLASS_NOC_THRESHOLD),
    ];
    measured
        .iter()
        .filter(|(value, budget)| value > budget)
        .map(|(value, budget)| crate::budget_severity(*value, *budget))
        .max()
}

/// A class declared for subclassing: abstract (`abstract class`, an `ABC`
/// or `Protocol` base, an `ABCMeta` metaclass) or a mixin. Chidamber and
/// Kemerer read a high NOC on such a base as reuse, not as a defect.
fn is_extension_point(class: &StructureSymbol) -> bool {
    let header = class.declaration.as_deref().unwrap_or_default();
    class.name.ends_with("Mixin")
        || crate::util::identifiers(header)
            .iter()
            .any(|word| matches!(word.as_str(), "abstract" | "ABC" | "ABCMeta" | "Protocol"))
}

pub(crate) fn orphan_symbol_findings(index: &StructureIndex) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (file_index, file) in index.files().iter().enumerate() {
        if !file.emittable || file.language != Language::Rust {
            continue;
        }
        for (symbol_index, symbol) in file.symbols.iter().enumerate() {
            if symbol.parent.is_some()
                || symbol.is_public
                || symbol.in_test
                || symbol.implicitly_used
                || symbol.name.len() < 4
                || !matches!(
                    symbol.kind,
                    SymbolKind::Constant
                        | SymbolKind::Static
                        | SymbolKind::TypeAlias
                        | SymbolKind::Union
                )
                || index.reference_resolution(file_index, symbol_index)
                    != ReferenceResolution::Unreferenced
            {
                continue;
            }
            findings.push(
                auditor_core::finding!(
                    "orphan_symbol",
                    "structural",
                    "Unreferenced symbol",
                    format!(
                        "Symbol `{}` defined at line {} has zero resolved source references beyond its definition",
                        symbol.name, symbol.line
                    ),
                    Severity::Medium,
                    Confidence::High,
                    &file.path,
                    Some(symbol.line),
                )
                .with_recommendation(format!(
                    "Verify that `{}` is intended for external use or remove it if orphaned.",
                    symbol.name
                ))
                .with_evidence("symbol", symbol.name.clone())
                .with_evidence("symbol_kind", symbol_kind_name(symbol.kind))
                .with_evidence("resolution", "unreferenced"),
            );
        }
    }
    findings
}

const CLASS_STRUCTURE: FindingText = FindingText {
    detector: "class_structure_metrics",
    title: "Class structure exceeds metric budget",
    recommendation: "Reduce class responsibility, inheritance depth, or coupling when the class owns unrelated behavior.",
};

/// CBO: the other repository classes that `class` and its methods (the
/// symbols in `owners`) reference by name, imports aside.
fn coupled_classes(
    file: &StructureFile,
    class: &StructureSymbol,
    owners: &BTreeSet<u32>,
    classes: &ClassIndex<'_>,
) -> usize {
    file.references
        .iter()
        .filter(|reference| {
            reference.name != class.name
                && classes.contains_name(&reference.name)
                && reference.kind != auditor_ast::ReferenceKind::Import
                && reference.owner.is_some_and(|owner| owners.contains(&owner))
                && class.span.start_byte <= reference.span.start_byte
                && reference.span.end_byte <= class.span.end_byte
        })
        .map(|reference| reference.name.as_str())
        .collect::<BTreeSet<_>>()
        .len()
}
