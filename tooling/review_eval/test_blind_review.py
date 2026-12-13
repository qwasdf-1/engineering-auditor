import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tooling.review_eval.baseline_arms import SubjectNames
from tooling.review_eval.blind_review import (
    items_of, judged, reviews, summarize, use_baselines_from, useful)
from tooling.review_eval.blind_render import Citations, render_ea, sheet

MAP = {
    "files": [{"id": "file:a", "path": "src/a.rs"}],
    "symbols": [{"id": "symbol:s", "file_id": "file:a", "kind": "fn", "name": "run",
                 "span": {"start_line": 3, "end_line": 9}}],
}
REPORT = {"findings": [{"id": "EA-1", "locations": [{"path": "src/a.rs", "line": 5}]}]}


def recommendation(identifier, summary):
    return {"recommendation_id": identifier, "summary": summary, "scope_ids": ["file:a"],
            "preconditions": ["tests exist"], "risks": [], "family": "refactor",
            "verification_steps": [{"method": "run the tests"}]}


class BlindReviewTest(unittest.TestCase):
    def setUp(self):
        self.names = SubjectNames(MAP, REPORT)

    def test_evidence_is_cited_by_path_and_line_without_ea_ids(self):
        citations = Citations(self.names)
        self.assertEqual(citations.cite("source-span:src/a.rs#L4-L8"), "src/a.rs:4-8")
        self.assertEqual(citations.cite("finding:EA-1"), "src/a.rs:5")
        self.assertEqual(citations.cite("symbol:s"), "`run` (fn) at src/a.rs:3-9")
        self.assertIsNone(citations.cite("module-cycle:1"))
        self.assertIsNone(citations.cite("finding:EA-gone"))
        self.assertEqual(citations.list(["file:a", "finding:EA-1", "file:a", "co-change:x"]),
                         " (src/a.rs; src/a.rs:5)")

    def test_quoted_ids_are_scrubbed_and_local_refs_only_for_arm_one(self):
        citations = Citations(self.names)
        text = "See finding:EA-1abcdef0 and EA-1, per (c5, r1); unlike r2 and c3."
        self.names.findings["EA-1abcdef0"] = REPORT["findings"][0]
        self.assertEqual(citations.scrub(text, False),
                         "See the scan finding at src/a.rs:5 and EA-1, per (c5, r1); unlike r2 "
                         "and c3.")
        self.assertEqual(citations.scrub(text, True),
                         "See the scan finding at src/a.rs:5 and EA-1, per; unlike an earlier "
                         "recommendation and an earlier claim.")

    def test_arm_one_answers_render_as_plain_text_in_plan_order(self):
        record = {"id_aliases": {"R2": "rec-2"}, "questions": [
            {"kind": "hotspot_assessment", "answer": {
                "verdicts": [{"subject": "file:a", "verdict": "medium"}],
                "claims": [{"proposition": "run is long.", "status": "supported",
                            "supporting_evidence_ids": ["finding:EA-1"], "assumptions": []}],
                "recommendations": [recommendation("rec-1", "Split run."),
                                    recommendation("rec-2", "Test run.")]}},
            {"kind": "remediation_plan", "answer": {
                "ranking": ["R2"],
                "set_aside": [{"recommendation_id": "rec-1", "disposition": "defer",
                               "reason": "low value"}]}},
            {"kind": "unreported_defects", "answer": None}]}
        hotspot, plan, defects = render_ea(record, self.names)
        self.assertIn("- Verdict: src/a.rs: medium", hotspot)
        self.assertIn("- run is long. (src/a.rs:5)", hotspot)
        self.assertIn("- Recommendation: Split run. (src/a.rs) First: tests exist Check: run the "
                      "tests", hotspot)
        self.assertTrue(plan.startswith("1. Test run."))
        self.assertIn("Set aside (defer): Split run. Reason: low value", plan)
        self.assertEqual(defects, "(no answer)")
        for text in (hotspot, plan):
            for hidden in ("EA-", "rec-", "supported", "refactor", "file:"):
                self.assertNotIn(hidden, text)

    def test_sheet_quotes_each_question_before_its_answer(self):
        text = sheet([("hotspot_assessment", "Assess:\n- a"), ("remediation_plan", "Plan.")],
                     ["answer one", None])
        self.assertIn("## Question 1: Hotspot assessment\n\n> Assess:\n> - a\n\n### Answer\n\n"
                      "answer one", text)
        self.assertIn("## Question 2: Remediation plan", text)
        self.assertIn("(no answer)", text)

    def test_judge_items_come_from_the_last_json_block(self):
        answer = 'notes\n```json\n{"items": [{"correct": true}]}\n```'
        self.assertEqual(items_of(answer), [{"correct": True}])
        self.assertIsNone(items_of("no block"))
        self.assertIsNone(items_of("```json\n{\"other\": 1}\n```"))

    def test_useful_needs_all_three_marks_and_something_new(self):
        item = {"correct": True, "specific": True, "actionable": True, "novelty": "adds_detail"}
        self.assertTrue(useful(item))
        self.assertFalse(useful({**item, "novelty": "restates"}))
        self.assertFalse(useful({**item, "correct": False}))
        self.assertFalse(useful({**item, "correct": "partly"}))

    def test_a_rerun_of_arm_one_is_scored_against_the_earlier_baselines(self):
        item = {"correct": True, "specific": True, "actionable": True, "novelty": "adds_detail"}
        with tempfile.TemporaryDirectory() as root, mock.patch.dict(
                os.environ, {"EA_ECOSYSTEM_CACHE": root}):
            def put(path, value):
                path = Path(root, path)
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(json.dumps(value))

            for label in ("old", "new"):
                put(f"review-inputs/{label}/r/inputs.json", {"commit": "c1"})
                put(f"review-inputs/{label}/r/audit.json", REPORT)
                put(f"review-inputs/{label}/r/review-1.json", {"spend": {
                    "input_tokens": 1, "cached_input_tokens": 0, "output_tokens": 1,
                    "requests": 1}})
                put(f"review-baselines/{label}/blind/labels/r/A.json", {"items": [item]})
            put("review-baselines/old/bare/r/run-1.json", {})
            put("review-baselines/old/blind/labels/r/B.json", {"items": [item, item]})
            put("review-baselines/old/blind/keys/r.json", {
                "A": {"arm": "ea", "run": 1, "record": f"{root}/review-inputs/old/r/review-1.json"},
                "B": {"arm": "bare", "run": 1, "record": f"{root}/review-baselines/old/bare/r/run-1.json"}})
            put("review-baselines/new/blind/keys/r.json", {
                "A": {"arm": "ea", "run": 1, "record": f"{root}/review-inputs/new/r/review-1.json"}})
            put("review-baselines/new/bare/r/run-1.json", {})
            self.assertEqual(len(reviews("new", "r")), 2)
            use_baselines_from("new", "old", ["r"])
            self.assertEqual([arm for arm, _, _ in reviews("new", "r")], ["ea"])
            with mock.patch("tooling.review_eval.blind_review.cost", return_value={}):
                arms = summarize("new", ["r"])
            self.assertEqual((arms["ea"]["reviews"], arms["ea"]["items"], arms["bare"]["items"]),
                             (1, 1, 2))
            self.assertEqual((arms["bare"]["incorrect"], arms["bare"]["partly"]), (0, 0))
            put("review-baselines/new/blind/labels/r/A.json",
                {"rubric": 2, "items": [{**item, "correct": "partly"}]})
            with self.assertRaises(SystemExit), mock.patch(
                    "tooling.review_eval.blind_review.cost", return_value={}):
                summarize("new", ["r"])
            put("review-baselines/old/blind/labels/r/B.json",
                {"rubric": 2, "items": [item, {**item, "correct": False}]})
            with mock.patch("tooling.review_eval.blind_review.cost", return_value={}):
                arms = summarize("new", ["r"])
            self.assertEqual((arms["ea"]["useful"], arms["ea"]["partly"], arms["ea"]["incorrect"],
                              arms["bare"]["incorrect"]), (0, 1, 0, 1))
            put("review-inputs/new/r/inputs.json", {"commit": "c2"})
            with self.assertRaises(SystemExit):
                use_baselines_from("new", "old", ["r"])

    def test_a_replay_is_scored_against_the_baselines_on_its_questions_alone(self):
        item = {"correct": True, "specific": True, "actionable": True, "novelty": "adds_detail"}
        hotspot = {"kind": "hotspot_assessment", "subject_ids": ["file:a"]}
        cause = {"kind": "shared_root_cause", "subject_ids": ["symbol:s"]}
        with tempfile.TemporaryDirectory() as root, mock.patch.dict(
                os.environ, {"EA_ECOSYSTEM_CACHE": root}):
            def put(path, value):
                path = Path(root, path)
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(json.dumps(value))
                return str(path)

            old = put("review-inputs/old/r/review-1.json", {"questions": [hotspot, cause]})
            new = put("review-inputs/new/r/review-1.json",
                      {"questions": [hotspot], "replay": {"kinds": ["hotspot_assessment"]}})
            put("review-baselines/new/blind/baselines.json", {"from": "old"})
            put("review-baselines/new/blind/keys/r.json",
                {"A": {"arm": "ea", "run": 1, "record": new}})
            put("review-baselines/new/blind/labels/r/A.json", {"items": [{**item, "question": 1}]})
            put("review-baselines/old/blind/keys/r.json",
                {"B": {"arm": "report", "run": 1, "record": old}})
            put("review-baselines/old/blind/labels/r/B.json", {"items": [
                {**item, "question": 1}, {**item, "question": 2}, {**item, "question": 2}]})
            with mock.patch("tooling.review_eval.blind_review.cost", return_value={}):
                arms = summarize("new", ["r"])
            self.assertEqual((arms["ea"]["items"], arms["report"]["items"]), (1, 1))

    def test_every_finished_run_of_arm_one_is_sheeted(self):
        with tempfile.TemporaryDirectory() as root, mock.patch.dict(
                os.environ, {"EA_ECOSYSTEM_CACHE": root}):
            source = Path(root, "review-inputs/l/r")
            source.mkdir(parents=True)
            for name, record in (("review-1", {}), ("review-3", {}), ("review-10", {}),
                                 ("review-2", {"stopped": "budget"}), ("review-x", {})):
                (source / f"{name}.json").write_text(json.dumps(record))
            self.assertEqual([run for _, run, _ in reviews("l", "r")], [1, 3, 10])

    def test_a_sheet_counts_as_judged_only_once_its_items_parsed(self):
        with tempfile.TemporaryDirectory() as root:
            labels = Path(root, "A.json")
            self.assertFalse(judged(labels))
            labels.write_text(json.dumps({"items": None}))
            self.assertFalse(judged(labels))
            labels.write_text(json.dumps({"items": []}))
            self.assertTrue(judged(labels))


if __name__ == "__main__":
    unittest.main()
