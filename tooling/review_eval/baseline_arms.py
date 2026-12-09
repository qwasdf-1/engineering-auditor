#!/usr/bin/env python3
"""Baseline arms for the Layer 6 value test (layer6-evaluation.md, "When
Layer 6 Is Done").

Arm 1 is EA's review on the Claude Code agent route, recorded by
`review_inputs.py prepare`. The baselines ask the same model the same
questions in one ordinary Claude Code session in the repository's checkout:

  bare    the questions only;
  report  the questions, with EA's scan (report, repository map, history
          digest, and the readable digest) in a readable directory.

Questions come from arm 1's record of the same repository: hotspot, shared
root cause, and architecture questions keep their subjects, named by path
and symbol rather than EA's IDs and without EA's findings; the defect
search and the plan, which arm 1 builds from its own answers, are asked in
general form so each arm builds on its own. The session is restricted like
the agent route's (no user or project settings, instructions, or memory; a
cleared environment) and offers only Read, Grep, and Glob.

  ask --label L --arm bare|report [--only ID ...] [--runs 2]
      [--model claude-haiku-5-5 | --route ROUTE] [--auditor PATH]
  discover --label L --variant open|metric [--only ID ...] [--runs 2]
      [--model claude-haiku-5-5]

`discover` is hotspot discovery (experiment B): one question in a session
that may also run read-only git and wc. `open` asks for the 8 top hotspot
files and the signals behind them, compared with the files EA's hotspot
questions chose; `metric` asks for EA's change ranking (production files by
first-parent commits in the history window times current lines), compared
with EA's own.

A model named `provider/model` is asked on OpenCode instead, restricted the
same way (opencode_session.py); one named `vibe/model`, on Mistral Vibe
through a read-only MCP server (vibe_session.py, repo_mcp.py). `ask --route`
takes the model from arm 1's OpenCode agent route, with the provider it
names and its free window.

Records go to $EA_ECOSYSTEM_CACHE/review-baselines/<label>/<arm>/<id>/
run-<n>.json, with each answer, its tokens, tool calls, seconds, and
context compactions, beside the session's stream. A finished run is kept.
An unfinished one (a usage limit, an API error) resumes: its answers are
kept, and the session is forked at its last answer and asked the rest, so
the model sees exactly what it would have; the earlier record is kept as
run-<n>.attempt-<k>.json and each attempt has its own stream. A run without
a resumable answer is asked again from the start.
"""

import argparse
import json
import shutil
import subprocess
import sys
import time
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tooling.ecosystem.run import REPO_ROOT, cache_root  # noqa: E402
from tooling.ecosystem.review_inputs import (  # noqa: E402
    fetch_commit, fetch_window, write_json)
from tooling.review_eval import opencode_session, vibe_session  # noqa: E402
from tooling.review_eval.claude_session import (  # noqa: E402
    QUESTION_SECONDS, TOOLS, ask_session, command, session_arguments)

ARMS = ("bare", "report")

PREAMBLE = (
    "You are reviewing the repository in the current directory as an experienced "
    "engineer would. I will ask a series of questions, one at a time. Answer each "
    "from the code you read: cite every claim with file paths and lines "
    "(path:line or path:start-end), say you are unsure rather than guess, and "
    "recommend a change only where the code supports one."
)
REPORT_NOTE = (
    "An engineering scan of this repository by Engineering Auditor, a static "
    "analysis tool, is in {ea}: report.md (the readable report: totals, "
    "then every finding under its detector), audit.json (every finding with its "
    "location and measured values), the repository map "
    "audit.repository-map.*.json (files, symbols, metrics, imports, and calls), "
    "and history.json (a digest of the last {days} days of git history: churn and "
    "co-change). Use it as you see fit."
)
HOTSPOT = (
    "Hotspot assessment. These files rank highest on complexity weighted by "
    "change, change history, size, coupling, or finding count:\n{subjects}\n\n"
    "For each file, decide whether it carries real maintenance or defect risk or "
    "whether the signal is benign (generated code, a stable table, a deliberate "
    "facade), and read what you need to tell. Give every file a verdict (high, "
    "medium, or low risk, or benign) with the reasons and the code they rest on. "
    "Recommend a change only where the evidence supports one."
)
SHARED_ROOT = (
    "Shared root cause. Different checks flagged several problems in this "
    "symbol:\n{subjects}\n\nIdentify the problems you see in it and decide whether "
    "one cause explains several of them. If one does, name the cause, cite the "
    "code, and recommend at most one change that fixes them together. If they "
    "are independent, say so and keep the separate fixes."
)
ARCHITECTURE = (
    "Architecture review. Infer the intended structure of this repository from "
    "names, documentation, and the module dependencies. Compare the actual "
    "dependencies with it and report each departure (such as a module dependency "
    "cycle or a module doing too much), citing the code. Assess in particular:"
    "\n{subjects}\n\nEvery area listed needs an assessment, even one that finds it "
    "acceptable. Recommend a direction for the structure where the evidence "
    "supports one."
)
DEFECTS = (
    "Unreported defects. Read the code of the files you judged high or medium "
    "risk and of the symbols where you found a shared cause, and look for real "
    "defects: wrong results, unhandled failures, races, leaks, broken invariants. "
    "For each one, cite the code and give its failure scenario: the inputs or "
    "state that make the code fail, and the wrong outcome. Report only what the "
    "code shows, not a style preference or a risk you cannot tie to a failure. "
    "Finding none is a valid answer. Do not recommend fixes here; the plan comes "
    "next."
)
PLAN = (
    "Remediation plan. Using your earlier answers, write an ordered plan. Each "
    "step is one change: say what it resolves (problems or defects from your "
    "earlier answers) and why it comes at that point in the order. Place every "
    "recommendation you made earlier either in a step or set aside as deferred or "
    "dropped, with a reason. Prefer few steps that matter over many small ones."
)


DISCOVER_TOOLS = TOOLS + ",Bash"
DISCOVER_ALLOWED = TOOLS + ",Bash(git log:*),Bash(git show:*),Bash(git shortlog:*),Bash(wc:*)"
LIST_FORMAT = (
    "End your answer with a JSON code block listing the files in rank order, "
    "highest first: ```json\n{{\"files\": [{{\"path\": \"...\"{fields}}}]}}\n```"
)
DISCOVER_OPEN = (
    "Find the 8 files in this repository that are its most important engineering "
    "hotspots: where maintenance or defect risk concentrates. You may read the "
    "code and run read-only git commands (git log, git show, git shortlog) and wc. "
    "Rank the 8, and for each one justify why it is a hotspot with the evidence, "
    "citing path:line, and name the signals or metrics you used to decide. "
)
DISCOVER_METRIC = (
    "Rank this repository's production source files (not tests, examples, "
    "documentation, generated or vendored data, or config files such as JSON, "
    "YAML, TOML, Markdown, or XML) by change weight: the number of commits on the "
    "first-parent line (git log --first-parent) from {start} to {head} (HEAD is "
    "{commit}) that changed the file, times the file's current line count. "
    "You may run read-only git commands (git log, git show, git shortlog) and wc. "
    "List the top 8 with each file's commit count, line count, and their product. "
)


class SubjectNames:
    """Names a record's subject IDs by path and symbol, from the scan."""

    def __init__(self, repository_map: dict, report: dict):
        self.files = {entry["id"]: entry["path"] for entry in repository_map["files"]}
        self.symbols = {entry["id"]: entry for entry in repository_map["symbols"]}
        self.findings = {entry["id"]: entry for entry in report["findings"]}

    def name(self, subject: str) -> str | None:
        if subject in self.files:
            return self.files[subject]
        if subject in self.symbols:
            symbol = self.symbols[subject]
            span = symbol.get("span", {})
            return (f"`{symbol['name']}` ({symbol['kind']}) at "
                    f"{self.files.get(symbol['file_id'], '?')}:"
                    f"{span.get('start_line', '?')}-{span.get('end_line', '?')}")
        finding = self.findings.get(subject.removeprefix("finding:"))
        if finding:
            paths = [location["path"] for location in finding.get("locations", [])
                     if location.get("path")]
            return ", ".join(dict.fromkeys(paths)) or None
        if subject.startswith("module-cycle:"):
            return "the module dependency cycles"
        return None

    def listed(self, subjects) -> str:
        names = dict.fromkeys(name for name in map(self.name, subjects) if name)
        return "\n".join(f"- {name}" for name in names)


def questions(record: dict, names: SubjectNames) -> list:
    """The baseline's questions, in arm 1's order, as (kind, text)."""
    asked = []
    for question in record["questions"]:
        kind = question["kind"]
        subjects = names.listed(question["subject_ids"])
        if kind == "hotspot_assessment":
            asked.append((kind, HOTSPOT.format(subjects=subjects)))
        elif kind == "shared_root_cause":
            asked.append((kind, SHARED_ROOT.format(subjects=subjects)))
        elif kind == "architecture_review":
            asked.append((kind, ARCHITECTURE.format(subjects=subjects)))
        elif kind == "unreported_defects":
            asked.append((kind, DEFECTS))
        elif kind == "remediation_plan":
            asked.append((kind, PLAN))
        else:
            raise SystemExit(f"arm 1 asked a question of unknown kind {kind}")
    return asked


def opening(arm: str, ea: Path, window_days: int, model: str = "") -> str:
    note = REPORT_NOTE.format(ea=ea, days=window_days) if arm == "report" else ""
    text = f"{PREAMBLE}\n\n{note}".rstrip() + "\n\n"
    # Vibe offers built-in tools it refuses, and arm 1 is told so too.
    return text + vibe_session.TOOLS_NOTE if runtime(model) == "vibe" else text


def runtime(model: str) -> str:
    """Vibe's models are named `vibe/model`, OpenCode's `provider/model`, and
    Claude Code's alone."""
    if model.startswith(vibe_session.PREFIX):
        return "vibe"
    return "opencode" if "/" in model else "claude_code"


def finished(path: Path) -> bool:
    """A run is finished when its record answered every question it asked."""
    if not path.exists():
        return False
    record = json.loads(path.read_text(encoding="utf-8"))
    return record["totals"]["answered"] >= record["question_count"]


def resume_point(record: dict | None) -> list:
    """The answers a run keeps when it is asked again: its leading answers, if
    the last one names the session and message to fork at; otherwise none."""
    kept = []
    for entry in (record or {}).get("questions", []):
        if entry["status"] != "answered":
            break
        kept.append(entry)
    if kept and kept[-1].get("session_id") and kept[-1].get("assistant_uuid"):
        return kept
    return []


def totals(entries: list) -> dict:
    keys = ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens",
            "output_tokens")
    summed = {key: sum((entry.get("usage") or {}).get(key, 0) or 0 for entry in entries)
              for key in keys}
    summed["tool_calls"] = sum(sum(entry["tool_calls"].values()) for entry in entries)
    summed["seconds"] = round(sum(entry["seconds"] for entry in entries), 1)
    summed["compactions"] = sum(entry["compactions"] for entry in entries)
    summed["answered"] = sum(entry["status"] == "answered" for entry in entries)
    return summed


def stage_report(auditor: Path, source: Path, ea: Path) -> None:
    """Copies EA's scan for the report arm and renders its readable digest.
    The repository map, written as one line, is staged one value per line so
    that a read or a search can reach past its first 2,000 characters."""
    ea.mkdir(parents=True, exist_ok=True)
    for path in [source / "audit.json", source / "history.json"]:
        shutil.copy2(path, ea / path.name)
    for path in source.glob("audit.repository-map.*.json"):
        value = json.loads(path.read_text(encoding="utf-8"))
        (ea / path.name).write_text(json.dumps(value, indent=1) + "\n", encoding="utf-8")
    digest = subprocess.run([str(auditor), "digest", "--report", str(source / "audit.json")],
                            capture_output=True, text=True, check=True).stdout
    (ea / "report.md").write_text(digest, encoding="utf-8")


def ask_repository(args: argparse.Namespace, repository: str) -> list:
    label, arm, runs = args.label, args.arm, args.runs
    route = (opencode_session.load_route(args.route) if args.route
             else {"model": args.model, "provider": None, "free_until": None})
    model = route["model"]
    source = cache_root() / "review-inputs" / label / repository
    inputs = json.loads((source / "inputs.json").read_text(encoding="utf-8"))
    record = json.loads((source / "review-1.json").read_text(encoding="utf-8"))
    if record.get("stopped"):
        raise SystemExit(f"arm 1's {repository} run 1 has not finished: {record['stopped']}")
    repository_map = json.loads(next(source.glob("audit.repository-map.*.json")).read_text())
    report = json.loads((source / "audit.json").read_text(encoding="utf-8"))
    asked = questions(record, SubjectNames(repository_map, report))
    out = cache_root() / "review-baselines" / label / arm / repository
    out.mkdir(parents=True, exist_ok=True)
    pending = [run for run in range(1, runs + 1) if not finished(out / f"run-{run}.json")]
    if not pending:
        return []
    ea = out / "ea" if arm == "report" else None
    if ea:
        stage_report(args.auditor.resolve(), source, ea)
    run_spec = {"label": label, "arm": arm, "repository": repository, "model": model,
                "provider": route["provider"], "free_until": route["free_until"],
                "commit": inputs["commit"], "asked": asked, "out": out, "ea": ea,
                "first": opening(arm, ea, inputs["window_days"], model),
                "checkout": cache_root() / "review-checkouts" / f"baseline-{arm}-{repository}"}
    written = []
    try:
        fetch_commit(inputs["url"], inputs["commit"], run_spec["checkout"])
        for run in pending:
            path = ask_run(run_spec, run)
            written.append(path)
            answered = json.loads(path.read_text(encoding="utf-8"))["totals"]["answered"]
            print(f"{arm} {repository} run {run}: {answered} of {len(asked)} answered",
                  flush=True)
    finally:
        shutil.rmtree(run_spec["checkout"], ignore_errors=True)
    return written


def set_aside(path: Path) -> tuple:
    """Keeps a run's earlier record as run-<n>.attempt-<k>.json; returns it (or
    None) and the number of the attempt about to start."""
    if not path.exists():
        return None, 1
    attempt = len(list(path.parent.glob(f"{path.stem}.attempt-*.json"))) + 1
    shutil.copy2(path, path.with_name(f"{path.stem}.attempt-{attempt}.json"))
    return json.loads(path.read_text(encoding="utf-8")), attempt + 1


def ask_run(run_spec: dict, run: int) -> Path:
    """Asks one run, resuming it after its last answer if it has one."""
    out, asked = run_spec["out"], run_spec["asked"]
    path = out / f"run-{run}.json"
    earlier, attempt = set_aside(path)
    kept = resume_point(earlier)
    stream = out / (f"run-{run}.stream.jsonl" if attempt == 1
                    else f"run-{run}.attempt-{attempt}.stream.jsonl")
    started = int(time.time())
    first = "" if kept else run_spec["first"]
    if runtime(run_spec["model"]) in ("opencode", "vibe"):
        module = opencode_session if runtime(run_spec["model"]) == "opencode" else vibe_session
        where = (run_spec["model"], run_spec["checkout"], run_spec["ea"], stream,
                 QUESTION_SECONDS)
        spec = (opencode_session.Session(*where, run_spec.get("provider"),
                                         run_spec.get("free_until"))
                if module is opencode_session else vibe_session.Session(*where))
        entries = kept + module.ask_session(spec, asked[len(kept):], first, kept)
    else:
        arguments = command(run_spec["model"], run_spec["ea"], session=session_arguments(kept))
        entries = kept + ask_session(arguments, run_spec["checkout"], asked[len(kept):], first,
                                     stream)
    attempts = (earlier or {}).get("attempts", []) + [
        {"attempt": attempt, "started_unix": started, "resumed_after": len(kept),
         "stream": stream.name}]
    write_json(path, {"schema_version": 2, "label": run_spec["label"], "arm": run_spec["arm"],
                      "repository": run_spec["repository"], "commit": run_spec["commit"],
                      "model": run_spec["model"], "runtime": runtime(run_spec["model"]),
                      "run": run,
                      "started_unix": earlier["started_unix"] if kept else started,
                      "opening": run_spec["first"], "question_count": len(asked),
                      "questions": entries, "totals": totals(entries), "attempts": attempts})
    return path


def production_files(repository_map: dict) -> dict:
    """Path to lines of each file EA counts as production code."""
    excluded = {"json", "yaml", "toml", "markdown", "xml", "text", "csv", "ini"}
    return {entry["path"]: entry["lines"] for entry in repository_map["files"]
            if entry.get("source_role") in ("production", "tooling") and entry["lines"] > 0
            and entry.get("language") not in excluded}


def change_ranking(repository_map: dict, history: dict) -> list:
    """EA's change ranking: production files by commits times lines."""
    lines = production_files(repository_map)
    ranked = [(entry["commits"] * lines[entry["path"]], entry["path"], entry["commits"],
               lines[entry["path"]]) for entry in history["files"] if entry["path"] in lines]
    ranked.sort(key=lambda row: (-row[0], row[1]))
    return [{"path": path, "commits": commits, "lines": count, "weight": weight}
            for weight, path, commits, count in ranked]


def hotspot_subjects(record: dict, names: SubjectNames) -> list:
    """The files EA's hotspot questions chose, in the order asked."""
    return [names.name(subject) for question in record["questions"]
            if question["kind"] == "hotspot_assessment" for subject in question["subject_ids"]]


def listed_files(answer: str | None) -> list:
    """The paths of the JSON block an answer ends with, in its order."""
    if not answer or "```json" not in answer:
        return []
    block = answer.rsplit("```json", 1)[1].split("```", 1)[0]
    try:
        return [entry["path"].removeprefix("./") for entry in json.loads(block)["files"]]
    except (ValueError, KeyError, TypeError, AttributeError):
        return []


def overlap(found: list, expected: list) -> dict:
    found, expected = found[:8], expected[:8]
    shared = [path for path in found if path in expected]
    return {"found": found, "expected": expected, "shared": shared,
            "only_found": [path for path in found if path not in expected],
            "only_expected": [path for path in expected if path not in found],
            "share": round(len(shared) / len(expected), 2) if expected else None}


def discover_repository(args: argparse.Namespace, repository: str) -> list:
    label, variant, runs, model = args.label, args.variant, args.runs, args.model
    source = cache_root() / "review-inputs" / label / repository
    inputs = json.loads((source / "inputs.json").read_text(encoding="utf-8"))
    record = json.loads((source / "review-1.json").read_text(encoding="utf-8"))
    repository_map = json.loads(next(source.glob("audit.repository-map.*.json")).read_text())
    report = json.loads((source / "audit.json").read_text(encoding="utf-8"))
    history = json.loads((source / "history.json").read_text(encoding="utf-8"))
    if variant == "open":
        text = DISCOVER_OPEN + LIST_FORMAT.format(fields="")
        expected = hotspot_subjects(record, SubjectNames(repository_map, report))
    else:
        text = DISCOVER_METRIC.format(
            start=history["covered_from"], head=history["head_date"],
            commit=inputs["commit"]) + LIST_FORMAT.format(fields=', "commits": 0, "lines": 0')
        expected = [row["path"] for row in change_ranking(repository_map, history)]
    out = cache_root() / "review-baselines" / label / f"discover-{variant}" / repository
    out.mkdir(parents=True, exist_ok=True)
    pending = [run for run in range(1, runs + 1) if not finished(out / f"run-{run}.json")]
    if not pending:
        return []
    checkout = cache_root() / "review-checkouts" / f"baseline-discover-{repository}"
    written = []
    try:
        fetch_window(inputs["url"], inputs["commit"], checkout, inputs["window_days"])
        for run in pending:
            path = out / f"run-{run}.json"
            attempt = set_aside(path)[1]
            entries = ask_session(command(model, None, DISCOVER_TOOLS, DISCOVER_ALLOWED),
                                  checkout, [(f"discover_{variant}", text)], "",
                                  out / (f"run-{run}.stream.jsonl" if attempt == 1 else
                                         f"run-{run}.attempt-{attempt}.stream.jsonl"))
            found = listed_files(entries[0]["answer"] if entries else None)
            write_json(path, {"schema_version": 1, "label": label, "variant": variant,
                              "repository": repository, "commit": inputs["commit"],
                              "model": model, "run": run, "question_count": 1,
                              "questions": entries, "totals": totals(entries),
                              "comparison": overlap(found, expected)})
            written.append(path)
            print(f"discover-{variant} {repository} run {run}: shared "
                  f"{overlap(found, expected)['share']}", flush=True)
    finally:
        shutil.rmtree(checkout, ignore_errors=True)
    return written


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    ask = sub.add_parser("ask")
    ask.add_argument("--label", required=True)
    ask.add_argument("--arm", choices=ARMS, required=True)
    ask.add_argument("--only", nargs="+", required=True)
    ask.add_argument("--runs", type=int, default=2)
    chosen = ask.add_mutually_exclusive_group()
    chosen.add_argument("--model", default="claude-haiku-5-5")
    chosen.add_argument("--route", type=Path, help="arm 1's OpenCode agent route")
    ask.add_argument("--auditor", type=Path, default=REPO_ROOT / "target" / "release" / "auditor")
    discover = sub.add_parser("discover")
    discover.add_argument("--label", required=True)
    discover.add_argument("--variant", choices=("open", "metric"), required=True)
    discover.add_argument("--only", nargs="+", required=True)
    discover.add_argument("--runs", type=int, default=2)
    discover.add_argument("--model", default="claude-haiku-5-5")
    args = parser.parse_args(argv)
    failed = 0
    for repository in args.only:
        run = discover_repository if args.command == "discover" else ask_repository
        written = run(args, repository)
        for path in written:
            record = json.loads(path.read_text(encoding="utf-8"))
            failed += record["totals"]["answered"] < record["question_count"]
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
