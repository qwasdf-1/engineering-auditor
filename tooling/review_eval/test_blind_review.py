import unittest

from tooling.review_eval.baseline_arms import SubjectNames
from tooling.review_eval.blind_review import Citations, items_of, render_ea, sheet, useful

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


if __name__ == "__main__":
    unittest.main()
