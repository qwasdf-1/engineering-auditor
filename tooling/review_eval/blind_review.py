#!/usr/bin/env python3
"""Blind scoring for the Layer 6 value test (experiment A).

Every review of a repository (arm 1's records and the bare and report
baselines from baseline_arms.py) is rendered into the same plain Markdown:
the baseline's wording of each question, then the answer, with EA's
evidence IDs written as paths and lines and EA-only fields (claim status,
recommendation family, patch verdicts) left out. Sheets get shuffled
letters; the key is kept apart from them.

A judge model, not the reviewed one, pre-labels each sheet with the
usefulness rubric (layer6-evaluation.md): it splits the answer into items
(claims and recommendations) and marks each correct, specific, actionable,
and its novelty against EA's report, reading the checkout and the report to
check. The operator confirms disputed items and a sample of the rest.

  sheets  --label L [--only ID ...] [--seed 7] [--baselines-from B]
  judge   --label L [--only ID ...] [--model claude-opus-5-5]
  summary --label L [--only ID ...]

Everything goes to $EA_ECOSYSTEM_CACHE/review-baselines/<label>/blind/.
With --baselines-from, only L's arm 1 is sheeted and judged; the bare and
report arms, their labels, and the staged scan are B's, already judged there
(a rerun of arm 1 against the same baselines). L and B must have scanned the
same commit into the same report.
"""

import argparse
import json
import random
import re
import shutil
import string
import sys
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tooling.ecosystem.run import cache_root  # noqa: E402
from tooling.ecosystem.review_inputs import fetch_commit, write_json  # noqa: E402
from tooling.review_eval.baseline_arms import (  # noqa: E402
    SubjectNames, questions, set_aside, totals)
from tooling.review_eval.claude_session import ask_session, command  # noqa: E402

TITLES = {"hotspot_assessment": "Hotspot assessment", "shared_root_cause": "Shared root cause",
          "architecture_review": "Architecture review", "unreported_defects": "Unreported defects",
          "remediation_plan": "Remediation plan"}

# The judge's rules. Rubric 2 added dispositions, "partly", and stated consequences.
RUBRIC = 2

JUDGE = """You are scoring one engineering review of the repository in the current
directory, blind: you are not told who or what wrote it. An engineering scan of the
repository by Engineering Auditor, a static analysis tool, is in {ea} (report.md is the
readable report, every finding under its detector; audit.json has every finding with
its measured values).

Split the review's answers into items: each distinct claim (a verdict and its reasons,
a cause, a defect, a structural problem), each distinct recommendation or plan step
(two changes proposed in one sentence are two items), and each disposition: a later
decision to drop, defer, or set aside an earlier recommendation, with the reason given.
Count a claim or recommendation once: where a later answer repeats it (a plan step
restating an earlier recommendation), it is the same item. A disposition is its own
item, scored on its reason; the recommendation it drops is scored on its own merits, not
on the reason it was dropped. Then score every item, checking it against the code (read
what you need; do not trust the review's citations without looking):

- correct: true, "partly", or false. True: what it says about the code is true,
  including the consequence it states (what goes wrong, what a change prevents); a
  recommendation is sound for the code as it is. An item whose mechanism is real but
  whose stated consequence cannot happen (the path is unreachable, a guard elsewhere
  already prevents it) is false; a change offered as cleanup, claiming no defect, can be
  true. "partly": the main point holds but a supporting detail is wrong or overstated (a
  wrong line or column, "duplicate" for a subset, a wrong example). False: the main point
  is wrong. A claim citing lines that do not show what it says is not correct.
- specific: it names the files, symbols, or behaviour concerned, not a generality.
- actionable: an engineer could act on it (fix, test, refactor, or decide to leave it).
- novelty, against the scan's report: "restates" (a finding or its recommendation
  already says it), "adds_detail" (follows from the report plus a look at the code, such
  as where and how to apply the report's own fix), or "beyond_report" (what the report
  cannot say: why a finding exists or how much it matters, a better fix, which findings
  are benign, a defect it did not report).

End with a JSON code block, and nothing after it:
```json
{{"items": [{{"question": 1, "item": "claim|recommendation|disposition", "text": "short paraphrase",
  "correct": true, "specific": true, "actionable": true, "novelty": "beyond_report",
  "note": "what you checked; what is wrong if anything is"}}]}}
```

The review:

{sheet}
"""


class Citations:
    """Writes EA's evidence IDs as paths and lines."""

    def __init__(self, names: SubjectNames):
        self.names = names

    def cite(self, evidence_id: str) -> str | None:
        kind, _, rest = evidence_id.partition(":")
        if kind == "source-span":
            path, _, lines = rest.partition("#L")
            return f"{path}:{lines.replace('-L', '-')}" if lines else path
        if kind == "history":
            return f"{rest} (git history)"
        if kind == "finding":
            finding = self.names.findings.get(rest)
            if not finding or not finding.get("locations"):
                return None
            location = finding["locations"][0]
            line = location.get("line")
            return f"{location['path']}:{line}" if line else location["path"]
        if kind in ("file", "symbol"):
            return self.names.name(evidence_id)
        return None

    def scrub(self, text: str, local_refs: bool) -> str:
        """Writes IDs quoted in free text the way citations are written. Answer-local
        refs (c5, r1) are only scrubbed where the arm has them, arm 1."""
        def finding(match):
            cited = self.cite(f"finding:{match.group(1)}")
            return f"the scan finding at {cited}" if cited else "a scan finding"

        text = re.sub(r"(?:finding:)?(EA-[0-9a-f]{6,})", finding, text)
        text = re.sub(r"(?:file|symbol):[0-9a-f]{16,}",
                      lambda match: self.cite(match.group(0)) or "a file", text)
        if not local_refs:
            return text
        text = re.sub(r"\b(?:engineering-claim|claim):[\w-]+", "an earlier claim", text)
        text = re.sub(r"\bcontextual-recommendation:[\w-]+", "an earlier recommendation", text)
        text = re.sub(r" ?\((?:[cr]\d+(?:,\s*|\s+and\s+)?)+\)", "", text)
        text = re.sub(r"\br\d+\b", "an earlier recommendation", text)
        return re.sub(r"\bc\d+\b", "an earlier claim", text)

    def list(self, evidence_ids) -> str:
        cited = dict.fromkeys(filter(None, map(self.cite, evidence_ids)))
        return f" ({'; '.join(cited)})" if cited else ""


def recommendation_text(recommendation: dict, citations: Citations) -> str:
    text = recommendation["summary"] + citations.list(recommendation.get("scope_ids", []))
    parts = [("First", recommendation.get("preconditions")),
             ("Risks", recommendation.get("risks")),
             ("Check", [step.get("method", "") for step in
                        recommendation.get("verification_steps", [])])]
    for label, values in parts:
        values = [value for value in values or [] if value]
        if values:
            text += f" {label}: {' '.join(values)}"
    return text


def claim_text(claim: dict, citations: Citations) -> str:
    text = claim["proposition"] + citations.list(claim.get("supporting_evidence_ids", []))
    if claim.get("failure_scenario"):
        text += f" Failure scenario: {claim['failure_scenario']}"
    if claim.get("assumptions"):
        text += f" Assumes: {'; '.join(claim['assumptions'])}"
    return text


def plan_lines(answer: dict, recommendations: dict, aliases: dict, citations: Citations) -> list:
    """The plan's steps in ranking order, then what it set aside and why."""
    lines = []
    for step, recommendation_id in enumerate(answer.get("ranking", []), 1):
        recommendation = recommendations.get(aliases.get(recommendation_id, recommendation_id))
        if recommendation:
            lines.append(f"{step}. {recommendation_text(recommendation, citations)}")
    for item in answer.get("set_aside", []):
        recommendation_id = item["recommendation_id"]
        recommendation = recommendations.get(aliases.get(recommendation_id, recommendation_id))
        summary = recommendation["summary"] if recommendation else "an earlier item"
        lines.append(f"- Set aside ({item['disposition']}): {summary} Reason: {item['reason']}")
    return lines


def render_ea(record: dict, names: SubjectNames) -> list:
    """Arm 1's answers as Markdown, one string per question."""
    citations = Citations(names)
    answers = [question.get("answer") for question in record["questions"]]
    recommendations = {recommendation["recommendation_id"]: recommendation
                       for answer in answers if answer
                       for recommendation in answer.get("recommendations", [])}
    aliases = record.get("id_aliases") or {}
    rendered = []
    for question, answer in zip(record["questions"], answers):
        if not answer:
            rendered.append("(no answer)")
            continue
        lines = [f"- Verdict: {names.name(verdict['subject'])}: {verdict['verdict']}"
                 for verdict in answer.get("verdicts", [])]
        lines += [f"- {claim_text(claim, citations)}" for claim in answer.get("claims", [])]
        if question["kind"] == "remediation_plan":
            lines += plan_lines(answer, recommendations, aliases, citations)
        else:
            lines += [f"- Recommendation: {recommendation_text(recommendation, citations)}"
                      for recommendation in answer.get("recommendations", [])]
        rendered.append("\n".join(lines) or "(no claims)")
    return rendered


def sheet(asked: list, answers: list) -> str:
    parts = []
    for index, (kind, text) in enumerate(asked, 1):
        answer = answers[index - 1] if index <= len(answers) and answers[index - 1] else (
            "(no answer)")
        parts.append(f"## Question {index}: {TITLES[kind]}\n\n> "
                     + text.replace("\n", "\n> ") + f"\n\n### Answer\n\n{answer.strip()}\n")
    return "\n".join(parts)


def blind_root(label: str) -> Path:
    return cache_root() / "review-baselines" / label / "blind"


def baselines_label(label: str) -> str:
    """The label whose bare and report arms this label's arm 1 is scored against."""
    path = blind_root(label) / "baselines.json"
    return json.loads(path.read_text())["from"] if path.exists() else label


def use_baselines_from(label: str, baselines: str, repositories: list) -> None:
    """Scores `label`'s arm 1 against `baselines`' arms, which must have seen the same scan."""
    for repository in repositories:
        ours, theirs = (cache_root() / "review-inputs" / name / repository
                        for name in (label, baselines))
        commits = [json.loads((root / "inputs.json").read_text())["commit"]
                   for root in (ours, theirs)]
        if commits[0] != commits[1] or (ours / "audit.json").read_bytes() != (
                theirs / "audit.json").read_bytes():
            raise SystemExit(f"{repository}: {label} and {baselines} scanned different "
                             f"commits or reports")
    blind_root(label).mkdir(parents=True, exist_ok=True)
    write_json(blind_root(label) / "baselines.json", {"from": baselines})


def repository_inputs(label: str, repository: str):
    source = cache_root() / "review-inputs" / label / repository
    names = SubjectNames(json.loads(next(source.glob("audit.repository-map.*.json")).read_text()),
                         json.loads((source / "audit.json").read_text(encoding="utf-8")))
    return source, names


def reviews(label: str, repository: str):
    """(arm, run, record path) of every finished review of the repository."""
    source = cache_root() / "review-inputs" / label / repository
    found = []
    for run in (1, 2):
        path = source / f"review-{run}.json"
        if path.exists() and not json.loads(path.read_text(encoding="utf-8")).get("stopped"):
            found.append(("ea", run, path))
    for arm in ("bare", "report") if baselines_label(label) == label else ():
        for run in (1, 2):
            path = cache_root() / "review-baselines" / label / arm / repository / f"run-{run}.json"
            if path.exists():
                found.append((arm, run, path))
    return found


def make_sheets(label: str, repository: str, seed: int) -> dict:
    source, names = repository_inputs(label, repository)
    asked = questions(json.loads((source / "review-1.json").read_text(encoding="utf-8")), names)
    found = reviews(label, repository)
    letters = list(string.ascii_uppercase[:len(found)])
    random.Random(f"{seed}:{repository}").shuffle(letters)
    out = blind_root(label) / "sheets" / repository
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    key = {}
    for letter, (arm, run, path) in zip(letters, found):
        record = json.loads(path.read_text(encoding="utf-8"))
        if arm == "ea":
            answers = render_ea(record, names)
        else:
            answers = [entry.get("answer") for entry in record["questions"]]
        citations = Citations(names)
        answers = [citations.scrub(answer, arm == "ea") if answer else answer
                   for answer in answers]
        (out / f"{letter}.md").write_text(sheet(asked, answers), encoding="utf-8")
        key[letter] = {"arm": arm, "run": run, "record": str(path)}
    keys = blind_root(label) / "keys"
    keys.mkdir(parents=True, exist_ok=True)
    write_json(keys / f"{repository}.json", key)
    return key


def items_of(answer: str | None) -> list | None:
    if not answer or "```json" not in answer:
        return None
    block = answer.rsplit("```json", 1)[1].split("```", 1)[0]
    try:
        return json.loads(block)["items"]
    except (ValueError, KeyError, TypeError):
        return None


def judged(labels: Path) -> bool:
    return labels.exists() and json.loads(labels.read_text())["items"] is not None


def judge_repository(label: str, repository: str, model: str) -> int:
    source, _ = repository_inputs(label, repository)
    inputs = json.loads((source / "inputs.json").read_text(encoding="utf-8"))
    sheets = sorted((blind_root(label) / "sheets" / repository).glob("*.md"))
    out = blind_root(label) / "labels" / repository
    out.mkdir(parents=True, exist_ok=True)
    pending = [path for path in sheets if not judged(out / f"{path.stem}.json")]
    if not pending:
        return 0
    ea = (cache_root() / "review-baselines" / baselines_label(label) / "report" / repository
          / "ea")
    if not (ea / "report.md").exists():
        raise SystemExit(f"{repository}: no staged scan in {ea}; run the report arm first")
    checkout = cache_root() / "review-checkouts" / f"blind-judge-{repository}"
    failed = 0
    try:
        fetch_commit(inputs["url"], inputs["commit"], checkout)
        for path in pending:
            prompt = JUDGE.format(ea=ea, sheet=path.read_text(encoding="utf-8"))
            attempt = set_aside(out / f"{path.stem}.json")[1]
            entries = ask_session(command(model, ea), checkout, [("judge", prompt)], "",
                                  out / (f"{path.stem}.stream.jsonl" if attempt == 1 else
                                         f"{path.stem}.attempt-{attempt}.stream.jsonl"))
            items = items_of(entries[0]["answer"] if entries else None)
            failed += items is None
            write_json(out / f"{path.stem}.json", {"sheet": path.name, "model": model,
                                                   "rubric": RUBRIC, "items": items,
                                                   "totals": totals(entries)})
            print(f"judged {repository} {path.stem}: "
                  f"{'no items' if items is None else len(items)}", flush=True)
    finally:
        shutil.rmtree(checkout, ignore_errors=True)
    return failed


def useful(item: dict) -> bool:
    return bool(item.get("correct") is True and item.get("specific") and item.get("actionable")
                and item.get("novelty") != "restates")


def cost(arm: str, record: dict) -> dict:
    if arm == "ea":
        spend = record["spend"]
        return {"input_tokens": spend["input_tokens"], "cached_input_tokens":
                spend["cached_input_tokens"], "output_tokens": spend["output_tokens"],
                "requests": spend["requests"]}
    summed = record["totals"]
    return {"input_tokens": summed["input_tokens"] + summed["cache_creation_input_tokens"]
            + summed["cache_read_input_tokens"], "cached_input_tokens":
            summed["cache_read_input_tokens"], "output_tokens": summed["output_tokens"],
            "tool_calls": summed["tool_calls"], "seconds": summed["seconds"],
            "compactions": summed["compactions"]}


def summarize(label: str, repositories: list) -> dict:
    arms, rubrics = {}, set()
    baselines = baselines_label(label)
    sources = [label] + ([baselines] if baselines != label else [])
    for repository, source in ((repository, source) for repository in repositories
                               for source in sources):
        key = json.loads((blind_root(source) / "keys" / f"{repository}.json").read_text())
        for letter, entry in key.items():
            if source != label and entry["arm"] == "ea":
                continue
            labels = blind_root(source) / "labels" / repository / f"{letter}.json"
            judgment = json.loads(labels.read_text()) if labels.exists() else {}
            items = judgment.get("items")
            if items is not None:
                rubrics.add(judgment.get("rubric", 1))
            record = json.loads(Path(entry["record"]).read_text(encoding="utf-8"))
            arm = arms.setdefault(entry["arm"], {"reviews": 0, "unjudged": 0, "items": 0,
                                                 "useful": 0, "incorrect": 0, "partly": 0,
                                                 "beyond_report": 0,
                                                 "cost": []})
            arm["reviews"] += 1
            arm["cost"].append({"repository": repository, "run": entry["run"],
                                **cost(entry["arm"], record)})
            if items is None:
                arm["unjudged"] += 1
                continue
            arm["items"] += len(items)
            arm["useful"] += sum(map(useful, items))
            arm["incorrect"] += sum(not item.get("correct") for item in items)
            arm["partly"] += sum(item.get("correct") == "partly" for item in items)
            arm["beyond_report"] += sum(useful(item) and item.get("novelty") == "beyond_report"
                                        for item in items)
    if len(rubrics) > 1:
        raise SystemExit(f"{label}: sheets were judged under rubrics {sorted(rubrics)}; "
                         "judge them again under one")
    for arm in arms.values():
        counted = arm["items"] or 1
        arm["useful_share"] = round(arm["useful"] / counted, 2)
        arm["incorrect_share"] = round(arm["incorrect"] / counted, 2)
        arm["partly_share"] = round(arm["partly"] / counted, 2)
        arm["beyond_report_share"] = round(arm["beyond_report"] / counted, 2)
    return arms


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    for name in ("sheets", "judge", "summary"):
        command_parser = sub.add_parser(name)
        command_parser.add_argument("--label", required=True)
        command_parser.add_argument("--only", nargs="+", required=True)
        if name == "sheets":
            command_parser.add_argument("--seed", type=int, default=7)
            command_parser.add_argument("--baselines-from", metavar="LABEL")
        if name == "judge":
            command_parser.add_argument("--model", default="claude-opus-5-5")
    args = parser.parse_args(argv)
    if args.command == "sheets":
        if args.baselines_from:
            use_baselines_from(args.label, args.baselines_from, args.only)
        for repository in args.only:
            key = make_sheets(args.label, repository, args.seed)
            print(f"{repository}: {len(key)} sheets")
        return 0
    if args.command == "judge":
        return 1 if sum(judge_repository(args.label, repository, args.model)
                        for repository in args.only) else 0
    summary = summarize(args.label, args.only)
    write_json(blind_root(args.label) / "summary.json", summary)
    print(json.dumps({arm: {key: value for key, value in entry.items() if key != "cost"}
                      for arm, entry in summary.items()}, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
