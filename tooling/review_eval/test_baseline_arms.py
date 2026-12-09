import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tooling.review_eval.baseline_arms import (
    DEFECTS, PLAN, SubjectNames, ask_run, change_ranking, finished, hotspot_subjects,
    listed_files, opening, overlap, questions, resume_point, runtime, set_aside, stage_report,
    totals)
from tooling.review_eval.claude_session import Turn, command, session_arguments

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

    def test_the_report_arm_s_scan_is_staged_with_the_map_one_value_per_line(self):
        temp = Path(tempfile.mkdtemp())
        source, ea, auditor = temp / "source", temp / "ea", temp / "auditor"
        source.mkdir()
        (source / "audit.json").write_text('{"findings": []}')
        (source / "history.json").write_text('{"window_days": 365}')
        (source / "audit.repository-map.abc.json").write_text(json.dumps(MAP))
        auditor.write_text("#!/bin/sh\necho '# digest of' \"$3\"\n")
        auditor.chmod(0o755)
        stage_report(auditor, source, ea)
        self.assertEqual((ea / "report.md").read_text(), f"# digest of {source / 'audit.json'}\n")
        self.assertEqual((ea / "history.json").read_text(), '{"window_days": 365}')
        staged = (ea / "audit.repository-map.abc.json").read_text()
        self.assertEqual(json.loads(staged), MAP)
        self.assertIn('\n   "path": "src/a.rs"', staged)

    def test_only_the_report_arm_is_told_of_the_scan(self):
        ea = Path("/scan")
        self.assertNotIn("Engineering Auditor", opening("bare", ea, 365))
        self.assertIn("in /scan: report.md", opening("report", ea, 365))
        self.assertNotIn("--add-dir", command("m", None))
        arguments = command("m", ea)
        self.assertEqual(arguments[arguments.index("--add-dir") + 1], "/scan")
        self.assertEqual(arguments[arguments.index("--tools") + 1], "Read,Grep,Glob")
        self.assertIn("--restricted", arguments)

    def test_a_vibe_session_is_told_its_built_in_tools_are_refused(self):
        self.assertEqual([runtime(model) for model in ("claude-haiku-5-5", "opencode/m",
                                                       "vibe/deepseek-v4-1-flash-1017")],
                         ["claude_code", "opencode", "vibe"])
        for arm in ("bare", "report"):
            text = opening(arm, Path("/scan"), 365, "vibe/m")
            self.assertTrue(text.endswith("every call to one is refused.\n\n"), arm)
            self.assertNotIn("refused", opening(arm, Path("/scan"), 365, "opencode/m"))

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

    def test_a_turn_names_its_session_and_last_message(self):
        turn = Turn()
        turn.take({"type": "system", "subtype": "init", "session_id": "s1"})
        turn.take({"type": "assistant", "uuid": "m1", "session_id": "s1",
                   "message": {"content": [{"type": "text", "text": "x"}]}})
        turn.take({"type": "result", "subtype": "success", "result": "ok", "session_id": "s1"})
        entry = turn.entry("hotspot_assessment", "q", 1)
        self.assertEqual((entry["session_id"], entry["assistant_uuid"]), ("s1", "m1"))

    def test_a_run_resumes_after_its_last_answer(self):
        answered = {"status": "answered", "session_id": "s1", "assistant_uuid": "m2"}
        record = {"questions": [dict(answered, assistant_uuid="m1"), answered,
                                {"status": "failed"}, answered]}
        self.assertEqual(resume_point(record), record["questions"][:2])
        self.assertEqual(session_arguments(resume_point(record)),
                         ["--resume", "s1", "--fork-session", "--resume-session-at", "m2"])
        self.assertEqual(resume_point({"questions": [{"status": "failed"}]}), [])
        self.assertEqual(resume_point({"questions": [{"status": "answered"}]}), [])
        self.assertEqual(resume_point(None), [])
        fresh = session_arguments([])
        self.assertEqual(fresh[0], "--session-id")
        kept = command("m", None, session=fresh)
        self.assertIn("--session-id", kept)
        self.assertNotIn("--no-session-persistence", kept)
        self.assertIn("--no-session-persistence", command("m", None))

    def test_asking_again_keeps_the_earlier_record_and_its_answers(self):
        with tempfile.TemporaryDirectory() as root:
            out = Path(root)
            asked = [("hotspot_assessment", "q1"), ("hotspot_assessment", "q2"),
                     ("remediation_plan", "q3")]
            entry = {"status": "answered", "session_id": "s1", "assistant_uuid": "m1",
                     "usage": {}, "tool_calls": {}, "seconds": 1, "compactions": 0}
            earlier = {"started_unix": 5, "question_count": 3,
                       "questions": [entry, dict(entry, status="failed")],
                       "totals": {"answered": 1}, "attempts": []}
            (out / "run-1.json").write_text(json.dumps(earlier))
            self.assertFalse(finished(out / "run-1.json"))
            spec = {"label": "l", "arm": "bare", "repository": "r", "model": "m", "commit": "c",
                    "asked": asked, "out": out, "ea": None, "first": "OPEN ",
                    "checkout": out}
            later = [dict(entry, session_id="s2", assistant_uuid="m3")] * 2
            with mock.patch("tooling.review_eval.baseline_arms.ask_session",
                            return_value=later) as session:
                ask_run(spec, 1)
            arguments, _, rest, first, stream = session.call_args.args
            self.assertEqual((rest, first, stream.name),
                             (asked[1:], "", "run-1.attempt-2.stream.jsonl"))
            self.assertIn("--resume-session-at", arguments)
            record = json.loads((out / "run-1.json").read_text())
            self.assertEqual(len(record["questions"]), 3)
            self.assertEqual(record["started_unix"], 5)
            self.assertEqual(record["attempts"][-1]["resumed_after"], 1)
            self.assertTrue(finished(out / "run-1.json"))
            self.assertEqual(json.loads((out / "run-1.attempt-1.json").read_text()), earlier)
            self.assertEqual(set_aside(out / "run-2.json"), (None, 1))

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
