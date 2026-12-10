"""Renders a review as the plain Markdown of a blind sheet (blind_review.py): EA's
evidence and finding IDs written as paths and lines, EA-only fields left out, and each
question's text quoted before its answer."""

import re

from tooling.review_eval.baseline_arms import SubjectNames

TITLES = {"hotspot_assessment": "Hotspot assessment", "shared_root_cause": "Shared root cause",
          "architecture_review": "Architecture review", "unreported_defects": "Unreported defects",
          "remediation_plan": "Remediation plan"}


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
