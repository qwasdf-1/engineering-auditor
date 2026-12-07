import unittest
from pathlib import Path

from tooling.review_eval.baseline_arms import (
    DEFECTS, PLAN, SubjectNames, Turn, change_ranking, command, hotspot_subjects, listed_files,
    opening, overlap, questions, totals)

MAP = {
    "files": [{"id": "file:a", "path": "src/a.rs"}, {"id": "file:b", "path": "src/b.rs"}],
    "symbols": [{"id": "symbol:s", "file_id": "file:a", "kind": "method", "name": "run",
                 "span": {"start_line": 10, "end_line": 40}}],
}
REPORT = {"findings": [{"id": "EA-1", "locations": [{"path": "src/b.rs"}, {"path": "src/b.rs"}]},
                       {"id": "EA-2", "locations": [{"path": "pkg"}]}]}


def question(kind, subjects):
    return {"kind": kind, "subject_ids": subjects}


class BaselineArmsTest(unittest.TestCase):
    def setUp(self):
        self.names = SubjectNames(MAP, REPORT)

    def test_subjects_are_named_by_path_and_symbol_without_findings(self):
        record = {"questions": [
            question("hotspot_assessment", ["file:a", "file:b"]),
            question("shared_root_cause", ["symbol:s"]),
            question("architecture_review", ["module-cycle:1", "finding:EA-1", "finding:EA-2",
                                             "finding:EA-unknown"]),
        ]}
        asked = questions(record, self.names)
        self.assertEqual([kind for kind, _ in asked],
                         ["hotspot_assessment", "shared_root_cause", "architecture_review"])
        self.assertIn("- src/a.rs\n- src/b.rs\n", asked[0][1])
        self.assertIn("- `run` (method) at src/a.rs:10-40\n", asked[1][1])
        self.assertIn("- the module dependency cycles\n- src/b.rs\n- pkg\n", asked[2][1])
        for _, text in asked:
            self.assertNotIn("EA-", text)
            self.assertNotIn("file:", text)

    def test_answer_built_questions_are_asked_in_general_form(self):
        record = {"questions": [question("unreported_defects", ["file:a"]),
                                question("remediation_plan", [])]}
        self.assertEqual(questions(record, self.names),
                         [("unreported_defects", DEFECTS), ("remediation_plan", PLAN)])

    def test_unknown_kind_stops(self):
        with self.assertRaises(SystemExit):
            questions({"questions": [question("mystery", [])]}, self.names)

    def test_only_the_report_arm_is_told_of_the_scan(self):
        ea = Path("/scan")
        self.assertNotIn("Engineering Auditor", opening("bare", ea, 365))
        self.assertIn("in /scan: report.md", opening("report", ea, 365))
        self.assertNotIn("--add-dir", command("m", None))
        arguments = command("m", ea)
        self.assertEqual(arguments[arguments.index("--add-dir") + 1], "/scan")
        self.assertEqual(arguments[arguments.index("--tools") + 1], "Read,Grep,Glob")
        self.assertIn("--restricted", arguments)

    def test_a_turn_counts_tools_and_compactions_until_its_result(self):
        turn = Turn()
        tool = {"type": "tool_use", "name": "Read"}
        self.assertFalse(turn.take({"type": "assistant", "message": {"content": [tool, tool]}}))
        self.assertFalse(turn.take({"type": "system", "subtype": "compact_boundary"}))
        self.assertTrue(turn.take({"type": "result", "subtype": "success", "result": "ok",
                                   "usage": {"input_tokens": 5, "output_tokens": 2}}))
        entry = turn.entry("hotspot_assessment", "q", 1.25)
        self.assertEqual((entry["status"], entry["answer"], entry["tool_calls"],
                          entry["compactions"]), ("answered", "ok", {"Read": 2}, 1))
        unanswered = Turn().entry("remediation_plan", "q", 3)
        self.assertEqual(unanswered["status"], "unanswered")
        refused = Turn()
        refused.take({"type": "result", "subtype": "success", "is_error": True,
                      "result": "You've hit your limit"})
        refused = refused.entry("remediation_plan", "q", 1)
        self.assertEqual((refused["status"], refused["answer"], refused["error"]),
                         ("failed", None, "You've hit your limit"))
        summed = totals([entry, unanswered, refused])
        self.assertEqual((summed["answered"], summed["tool_calls"], summed["input_tokens"],
                          summed["output_tokens"]), (1, 2, 5, 2))

    def test_change_ranking_is_production_files_by_commits_times_lines(self):
        repository_map = {"files": [
            {"path": "a.rs", "lines": 100, "source_role": "production", "language": "rust"},
            {"path": "b.rs", "lines": 300, "source_role": "tooling", "language": "rust"},
            {"path": "t.rs", "lines": 900, "source_role": "test", "language": "rust"},
            {"path": "c.toml", "lines": 900, "source_role": "production", "language": "toml"},
            {"path": "e.rs", "lines": 0, "source_role": "production", "language": "rust"}]}
        history = {"files": [{"path": "a.rs", "commits": 4}, {"path": "b.rs", "commits": 1},
                             {"path": "t.rs", "commits": 9}, {"path": "c.toml", "commits": 9},
                             {"path": "e.rs", "commits": 9}, {"path": "gone.rs", "commits": 9}]}
        self.assertEqual([(row["path"], row["weight"])
                          for row in change_ranking(repository_map, history)],
                         [("a.rs", 400), ("b.rs", 300)])

    def test_hotspot_subjects_are_the_hotspot_questions_files(self):
        record = {"questions": [question("hotspot_assessment", ["file:b"]),
                                question("shared_root_cause", ["symbol:s"]),
                                question("hotspot_assessment", ["file:a"])]}
        self.assertEqual(hotspot_subjects(record, self.names), ["src/b.rs", "src/a.rs"])

    def test_listed_files_reads_the_last_json_block(self):
        answer = ('```json\n{"files": [{"path": "old"}]}\n```\nso:\n'
                  '```json\n{"files": [{"path": "./a"}, {"path": "b"}]}\n```')
        self.assertEqual(listed_files(answer), ["a", "b"])
        self.assertEqual(listed_files("no list"), [])
        self.assertEqual(listed_files("```json\nnot json\n```"), [])

    def test_overlap_compares_the_top_eight(self):
        result = overlap(["a", "x", "b"], ["a", "b", "c", "d"])
        self.assertEqual((result["shared"], result["only_found"], result["only_expected"],
                          result["share"]), (["a", "b"], ["x"], ["c", "d"], 0.5))
        self.assertEqual(len(overlap(list("abcdefghij"), list("abcdefghij"))["found"]), 8)


if __name__ == "__main__":
    unittest.main()
