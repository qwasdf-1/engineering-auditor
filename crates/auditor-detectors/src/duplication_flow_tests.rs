use super::*;
use auditor_ast::{AstLang, AstParser};
use std::time::{SystemTime, UNIX_EPOCH};

/// Each function's effect hashes, sorted: equal when two functions do the
/// same things, whatever their order.
fn effect_sets(source: &str) -> Vec<Vec<u64>> {
    effect_sets_in(AstLang::Python, source)
}

fn effect_sets_in(language: AstLang, source: &str) -> Vec<Vec<u64>> {
    let tree = AstParser::new().unwrap().parse(&language, source).unwrap();
    function_prints(tree.root_node())
        .into_iter()
        .map(|print| {
            let mut hashes = print
                .effects
                .iter()
                .map(|(hash, _)| *hash)
                .collect::<Vec<_>>();
            hashes.sort_unstable();
            hashes
        })
        .collect()
}

fn same_effects(source: &str) -> bool {
    let sets = effect_sets(source);
    assert_eq!(sets.len(), 2, "{source}");
    sets[0] == sets[1]
}

#[test]
fn swapping_independent_statements_keeps_the_effects() {
    assert!(same_effects(
        "def first(order, region):
    report.add(order.total)
    audit.record(region.code)

def second(order, region):
    audit.record(region.code)
    report.add(order.total)
"
    ));
}

#[test]
fn swapping_a_read_past_its_reassignment_changes_the_effects() {
    assert!(!same_effects(
        "def first(source, log):
    value = source.first()
    log.write(value)
    value = source.second()
    out.write(value)

def second(source, log):
    value = source.first()
    value = source.second()
    log.write(value)
    out.write(value)
"
    ));
}

#[test]
fn inlining_a_temporary_keeps_the_effects() {
    assert!(same_effects(
        "def first(a, b):
    log.info(a)
    total = a + b
    return total

def second(a, b):
    log.info(a)
    return a + b
"
    ));
}

#[test]
fn renamed_and_reordered_parameters_keep_the_effects() {
    assert!(same_effects(
        "def first(a, b):
    log.info(a)
    return a - b

def second(right, left):
    log.info(left)
    return left - right
"
    ));
}

#[test]
fn swapped_operands_of_a_subtraction_change_the_effects() {
    assert!(!same_effects(
        "def first(a, b):
    log.info(a)
    return a - b

def second(a, b):
    log.info(a)
    return b - a
"
    ));
}

#[test]
fn appends_to_one_receiver_keep_their_order() {
    assert!(!same_effects(
        "def first(self, source):
    self.items.append(source.head)
    self.items.append(source.tail)

def second(self, source):
    self.items.append(source.tail)
    self.items.append(source.head)
"
    ));
}

#[test]
fn opposite_branches_change_the_effects() {
    assert!(!same_effects(
        "def first(flag, value):
    if flag.ready:
        sink.put(value)
    else:
        sink.drop(value)

def second(flag, value):
    if flag.ready:
        sink.drop(value)
    else:
        sink.put(value)
"
    ));
}

const SUMMARIZE: &str = "def summarize(orders, region):
    totals = compute_totals(orders, region.code)
    shipping = estimate_shipping(orders, region.zone, region.carrier)
    tax = lookup_tax(region.code, totals.subtotal)
    report.add_line(\"subtotal\", totals.subtotal, region.currency)
    audit.record(region.code, len(orders), totals.count)
    if shipping.express:
        notify(region.owner, shipping.eta, totals.count)
    log.debug(region.code, totals.subtotal, shipping.cost)
    return {\"total\": totals.subtotal + shipping.cost + tax.amount, \"region\": region.code}
";

/// `SUMMARIZE` with its statements reordered, its locals and parameters
/// renamed, its parameters swapped, and one temporary inlined.
const DIGEST: &str = "def digest(area, items):
    sums = compute_totals(items, area.code)
    audit.record(area.code, len(items), sums.count)
    post = estimate_shipping(items, area.zone, area.carrier)
    log.debug(area.code, sums.subtotal, post.cost)
    report.add_line(\"subtotal\", sums.subtotal, area.currency)
    if post.express:
        notify(area.owner, post.eta, sums.count)
    levy = lookup_tax(area.code, sums.subtotal).amount
    return {\"total\": sums.subtotal + post.cost + levy, \"region\": area.code}
";

fn python_file(name: &str, source: &str) -> crate::AuditedFile {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "engineering-auditor-flow-{name}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let absolute = root.join("orders.py");
    std::fs::write(&absolute, source).unwrap();
    crate::AuditedFile {
        absolute,
        relative: "orders.py".into(),
        language: Language::Python,
        bytes: source.len() as u64,
        role: crate::SourceRole::Production,
    }
}

/// The reordered duplicates in `source`, alone and as a full scan reports
/// them beside the token clone detectors.
fn detect(name: &str, source: &str) -> (Vec<Finding>, Vec<Finding>) {
    let files = [python_file(name, source)];
    let cache = util::FileCache::new(&files);
    let mut repo_ast = auditor_ast::RepoAst::new();
    let method = crate::AnalysisMethod::Ast;
    let alone = equivalent_duplicate_detect(AstScan::new(&files, method, &cache, &mut repo_ast));
    let mut all = copy_paste_detect(AstScan::new(&files, method, &cache, &mut repo_ast));
    all.extend(near_duplicate_detect(AstScan::new(
        &files,
        method,
        &cache,
        &mut repo_ast,
    )));
    all.extend(alone.iter().cloned());
    drop_superseded_clones(&mut all);
    all.retain(|finding| finding.detector == DETECTOR);
    let _ = std::fs::remove_dir_all(files[0].absolute.parent().unwrap());
    (alone, all)
}

#[test]
fn reordered_renamed_functions_are_reported_once() {
    let (alone, reported) = detect("reordered", &format!("{SUMMARIZE}\n\n{DIGEST}"));
    assert_eq!(alone.len(), 1, "{alone:#?}");
    assert_eq!(reported.len(), 1);
    let finding = &alone[0];
    assert_eq!(finding.detector, DETECTOR);
    assert_eq!(
        finding.evidence.get("occurrence_count"),
        Some(&auditor_core::EvidenceValue::from(2usize))
    );
    assert!(matches!(
        finding.evidence.get("reordered"),
        Some(auditor_core::EvidenceValue::Integer(count)) if *count > 0
    ));
}

#[test]
fn functions_a_token_clone_detector_reports_are_skipped() {
    let copy = SUMMARIZE.replace("def summarize", "def summarize_again");
    let (alone, reported) = detect("covered", &format!("{SUMMARIZE}\n\n{copy}"));
    assert_eq!(alone.len(), 1);
    assert!(reported.is_empty(), "{reported:#?}");
}

#[test]
fn small_functions_are_not_reported() {
    let small = "def first(order, region):
    report.add(order.total)
    audit.record(region.code)

def second(area, item):
    audit.record(area.code)
    report.add(item.total)
";
    assert!(detect("small", small).0.is_empty());
}

#[test]
fn many_updates_of_one_name_in_a_loop_stay_linear() {
    // Each `state |= ..` reaches the others through the loop; expanding
    // them without memoizing tries every order (libuv's tty writer).
    let updates = (0..16)
        .map(|bit| format!("        if byte.flag{bit}:\n            state |= {bit}\n"))
        .collect::<String>();
    let source = format!(
        "def parse(data):\n    state = 0\n    for byte in data:\n{updates}        sink.put(state)\n    log.done(state)\n"
    );
    assert_eq!(effect_sets(&source).len(), 1);
}

#[test]
fn different_values_for_a_go_named_result_change_the_effects() {
    // A bare `return` returns `err`, so what is assigned to it is an effect
    // (gin's RunTLS and RunQUIC differ only there).
    let sets = effect_sets_in(
        AstLang::Go,
        "package p

func first(addr string) (err error) {
	log.Print(addr)
	err = serveTLS(addr)
	return
}

func second(addr string) (err error) {
	log.Print(addr)
	err = serveQUIC(addr)
	return
}
",
    );
    assert_eq!(sets.len(), 2);
    assert_ne!(sets[0], sets[1]);
}
