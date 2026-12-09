import json
import os
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest import mock

from tooling.review_eval import vibe_session

# A stand-in for `vibe`: logs its arguments, environment, and config, then
# replies by the prompt's second-to-last word: "answer" finishes with a read
# and an answer, "builtin" runs a built-in tool, "unconnected" finishes with
# its MCP server unconnected, and "interrupted" stops at its time limit.
FAKE = """#!/usr/bin/env python3
import json, os, sys, time
args = sys.argv[1:]
after = lambda flag: args[args.index(flag) + 1] if flag in args else None
prompt = open(after("--prompt-file")).read()
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write(json.dumps({"args": args, "prompt": prompt, "env": sorted(os.environ),
                          "config": open(os.path.join(os.environ["VIBE_HOME"],
                                                      "config.toml")).read()}) + "\\n")
session = after("--resume") or "ses-new"
word = prompt.split()[-2]
def emit(event):
    print(json.dumps({"sessionId": session, **event}), flush=True)
def export(outcome="finished", **more):
    with open(os.path.join(after("--output-dir"), "export.json"), "w") as out:
        json.dump({"outcome": outcome, "session_id": session, "cost_usd": 0.0, "steps": 3,
                   "usage": {"input_tokens": 100, "cached_input_tokens": 60,
                             "output_tokens": 7}, **more}, out)
os.makedirs(after("--output-dir"), exist_ok=True)
emit({"type": "effect", "detail": {"toolName": "file_system.bash"},
      "state": {"status": "failed", "error": {"code": "tool_denied"}}})
emit({"type": "effect", "detail": {"toolName": "search_tool_functions"},
      "state": {"status": "completed"}})
if word == "builtin":
    emit({"type": "effect", "detail": {"toolName": "file_system.read_file"},
          "state": {"status": "completed"}})
    time.sleep(30)
emit({"type": "effect", "detail": {"toolName": "mcp_repo.read"}, "state": {"status": "completed"}})
emit({"id": "assistant-1", "type": "message", "role": "assistant",
      "content": [{"type": "text", "text": "Let me look."}]})
emit({"id": "assistant-2", "type": "message", "role": "assistant",
      "content": [{"type": "text", "text": "Answer to "}, {"type": "text", "text": prompt.split()[-1]}]})
if word == "unconnected":
    export(warnings=[{"source": "integrations_unavailable",
                      "message": "MCP server 'repo' failed to connect"}])
elif word == "interrupted":
    export("interrupted", stop_reason="time_limit")
    sys.exit(3)
else:
    export()
"""


class VibeSessionTest(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp())
        fake = self.temp / "vibe"
        fake.write_text(FAKE)
        fake.chmod(0o755)
        self.log = self.temp / "calls.jsonl"
        patched = mock.patch.dict(os.environ, {"EA_VIBE_BIN": str(fake), "FAKE_LOG": str(self.log),
                                               "MISTRAL_API_KEY": "k3y", "SECRET_TOKEN": "x"})
        patched.start()
        self.addCleanup(patched.stop)
        # The fake needs its log path, which the cleared environment drops.
        kept = mock.patch.object(vibe_session, "KEPT_ENVIRONMENT",
                                 vibe_session.KEPT_ENVIRONMENT + ("FAKE_LOG",))
        kept.start()
        self.addCleanup(kept.stop)

    def calls(self):
        return [json.loads(line) for line in self.log.read_text().splitlines()]

    def ask(self, asked, kept=(), ea=None, stream="run-1.stream.jsonl"):
        spec = vibe_session.Session("vibe/deepseek-v4-1-flash-1017", self.temp, ea,
                                    self.temp / stream, 60)
        return vibe_session.ask_session(spec, asked, "" if kept else "Opening. ", list(kept))

    def test_questions_resume_one_restricted_session(self):
        entries = self.ask([("hotspot", "answer one"), ("plan", "answer two")])
        self.assertEqual([e["status"] for e in entries], ["answered", "answered"])
        self.assertEqual(entries[0]["answer"], "Answer to one")
        self.assertEqual(entries[0]["tool_calls"],
                         {"search_tool_functions": 1, "mcp_repo.read": 1})
        self.assertEqual(entries[0]["refused_tool_calls"], {"file_system.bash": 1})
        self.assertEqual(entries[0]["usage"], {"input_tokens": 40, "cache_read_input_tokens": 60,
                                               "cache_creation_input_tokens": 0,
                                               "output_tokens": 7})
        self.assertEqual((entries[0]["session_id"], entries[0]["assistant_uuid"]),
                         ("ses-new", "assistant-2"))
        first, second = self.calls()
        self.assertEqual(first["prompt"], "Opening. answer one")
        self.assertEqual(second["prompt"], "answer two")
        after = lambda call, flag: call["args"][call["args"].index(flag) + 1]
        self.assertEqual(after(first, "--model"), "deepseek-v4-1-flash-1017")
        self.assertNotIn("--resume", first["args"])
        self.assertEqual(after(second, "--resume"), "ses-new")
        self.assertNotIn("--model", second["args"])
        self.assertEqual(after(first, "--approval-policy"), "ask")
        self.assertNotIn("SECRET_TOKEN", first["env"])
        self.assertIn("MISTRAL_API_KEY", first["env"])
        config = tomllib.loads(first["config"])
        self.assertEqual(config["default_approval_policy"], "ask")
        self.assertFalse(config["include_project_context"])
        self.assertFalse(config["enable_background_processes"])
        self.assertFalse(config["enable_subagents"])
        self.assertEqual(config["enabled_tools"],
                         ["repo_read", "repo_grep", "repo_glob", "repo_list"])
        self.assertEqual(config["tools"]["repo_grep"], {"permission": "always"})
        server = config["mcp_servers"][0]
        self.assertEqual(server["args"][-1], str(self.temp))
        self.assertTrue(server["args"][1].endswith("repo_mcp.py"))

    def test_the_report_arm_s_server_also_reads_the_staged_scan(self):
        self.ask([("hotspot", "answer one")], ea=self.temp / "ea")
        server = tomllib.loads(self.calls()[0]["config"])["mcp_servers"][0]
        self.assertEqual(server["args"][-2:], [str(self.temp), str(self.temp / "ea")])
        after = lambda flag: server["args"][server["args"].index(flag) + 1]
        self.assertEqual(after("--once"), str(self.temp / "ea"))
        self.assertTrue(after("--ledger").endswith(".vibe-home/repo_mcp.returned.json"))

    def test_a_built_in_tool_that_runs_fails_the_turn_and_stops_the_run(self):
        entries = self.ask([("hotspot", "builtin one"), ("plan", "answer two")])
        self.assertEqual(len(entries), 1)
        self.assertEqual(entries[0]["status"], "failed")
        self.assertEqual(entries[0]["error"], "a built-in tool ran: file_system.read_file")
        self.assertLess(entries[0]["seconds"], 20)

    def test_an_unconnected_server_or_an_interrupted_turn_fails(self):
        entries = self.ask([("hotspot", "unconnected one")])
        self.assertEqual((entries[0]["status"], entries[0]["error"]),
                         ("failed", "MCP server 'repo' failed to connect"))
        entries = self.ask([("hotspot", "interrupted one")], stream="run-2.stream.jsonl")
        self.assertEqual((entries[0]["status"], entries[0]["error"]),
                         ("failed", "interrupted: time_limit"))
        self.assertIsNone(entries[0]["answer"])

    def test_a_resumed_run_continues_its_session_in_the_run_s_vibe_home(self):
        self.ask([("hotspot", "answer one")])
        kept = [{"session_id": "ses-old", "assistant_uuid": "assistant-2", "status": "answered"}]
        self.ask([("plan", "answer two")], kept=kept, stream="run-1.attempt-2.stream.jsonl")
        first, resumed = self.calls()
        self.assertEqual(resumed["args"][resumed["args"].index("--resume") + 1], "ses-old")
        self.assertEqual(resumed["prompt"], "answer two")
        self.assertTrue((self.temp / "run-1.vibe-home").is_dir())
        self.assertFalse((self.temp / "run-1.attempt-2.vibe-home").exists())
        self.assertTrue((self.temp / "run-1.attempt-2.vibe-turns" / "question-2.md").exists())

    def test_without_the_key_nothing_runs(self):
        with mock.patch.dict(os.environ, {"MISTRAL_API_KEY": ""}):
            with self.assertRaises(SystemExit):
                self.ask([("hotspot", "answer one")])
        self.assertFalse(self.log.exists())


if __name__ == "__main__":
    unittest.main()
