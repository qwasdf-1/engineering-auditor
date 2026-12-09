import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tooling.review_eval import opencode_session

# A stand-in for `opencode run`: logs its arguments and environment, then
# replies by the message's second-to-last word: "answer" gives a finished turn
# with a read, "retried" the same after a transient retry event, and "refuse"
# an error event.
FAKE = """#!/usr/bin/env python3
import json, os, sys
args = sys.argv[1:]
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write(json.dumps({"args": args, "config": os.environ.get("OPENCODE_CONFIG_CONTENT"),
                          "env": sorted(os.environ)}) + "\\n")
session = args[args.index("--session") + 1] if "--session" in args else "ses_new"
if "--fork" in args:
    session += "_fork"
message = args[-1]
def emit(event):
    print(json.dumps({"sessionID": session, **event}), flush=True)
if message.split()[-2] == "refuse":
    emit({"type": "error", "error": {"name": "FreeUsageLimitError", "data": {"message": "Free usage limit reached"}}})
    sys.exit(1)
if message.split()[-2] == "retried":
    emit({"type": "retry", "error": {"name": "provider.rate-limit", "message": "overloaded"}})
emit({"type": "tool_use", "part": {"tool": "read", "messageID": "msg_1"}})
emit({"type": "step_finish", "part": {"reason": "tool-calls", "messageID": "msg_1", "cost": 0.01,
      "tokens": {"input": 100, "output": 5, "reasoning": 2, "cache": {"read": 10, "write": 0}}}})
emit({"type": "text", "part": {"messageID": "msg_2", "text": "Answer to " + message.split()[-1]}})
emit({"type": "step_finish", "part": {"reason": "stop", "messageID": "msg_2", "cost": 0.02,
      "tokens": {"input": 20, "output": 30, "reasoning": 0, "cache": {"read": 90, "write": 0}}}})
"""


class OpencodeSessionTest(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp())
        fake = self.temp / "opencode"
        fake.write_text(FAKE)
        fake.chmod(0o755)
        self.log = self.temp / "calls.jsonl"
        patched = mock.patch.dict(os.environ, {"EA_OPENCODE_BIN": str(fake),
                                               "FAKE_LOG": str(self.log),
                                               "SECRET_TOKEN": "x"})
        patched.start()
        self.addCleanup(patched.stop)
        # The fake needs its log path, which the cleared environment drops.
        kept = mock.patch.object(opencode_session, "KEPT_ENVIRONMENT",
                                 opencode_session.KEPT_ENVIRONMENT + ("FAKE_LOG",))
        kept.start()
        self.addCleanup(kept.stop)

    def calls(self):
        return [json.loads(line) for line in self.log.read_text().splitlines()]

    def ask(self, asked, kept=(), ea=None):
        spec = opencode_session.Session("opencode/model-free", self.temp, ea,
                                        self.temp / "run-1.stream.jsonl", 60)
        return opencode_session.ask_session(spec, asked, "" if kept else "Opening. ", list(kept))

    def test_questions_continue_one_restricted_session(self):
        entries = self.ask([("hotspot", "answer one"), ("plan", "answer two")])
        self.assertEqual([e["status"] for e in entries], ["answered", "answered"])
        self.assertEqual(entries[0]["answer"], "Answer to one")
        self.assertEqual(entries[0]["tool_calls"], {"read": 1})
        self.assertEqual(entries[0]["usage"], {"input_tokens": 120, "output_tokens": 37,
                                               "cache_read_input_tokens": 100,
                                               "cache_creation_input_tokens": 0})
        self.assertEqual(entries[0]["cost_usd"], 0.03)
        self.assertEqual((entries[0]["session_id"], entries[0]["assistant_uuid"]),
                         ("ses_new", "msg_2"))
        first, second = self.calls()
        self.assertEqual(first["args"][-1], "Opening. answer one")
        self.assertNotIn("--session", first["args"])
        self.assertEqual(second["args"][-3:], ["--session", "ses_new", "answer two"])
        self.assertNotIn("SECRET_TOKEN", first["env"])
        config = json.loads(first["config"])["agent"]["baseline"]
        self.assertEqual(config["tools"], {"*": False, "read": True, "grep": True,
                                           "glob": True, "list": True})
        self.assertEqual(config["permission"]["*"], "deny")
        self.assertEqual(config["permission"]["external_directory"], "deny")

    def test_the_report_arm_may_read_the_staged_scan(self):
        self.ask([("hotspot", "answer one")], ea=self.temp / "ea")
        permission = json.loads(self.calls()[0]["config"])["agent"]["baseline"]["permission"]
        ea = self.temp / "ea"
        self.assertEqual(permission["external_directory"], {str(ea): "allow", f"{ea}/**": "allow"})

    def test_a_transient_retry_does_not_fail_a_turn_that_answers(self):
        entries = self.ask([("hotspot", "retried one"), ("plan", "answer two")])
        self.assertEqual([e["status"] for e in entries], ["answered", "answered"])
        self.assertEqual((entries[0]["retries"], entries[0]["error"]), (1, None))

    def test_a_refused_turn_fails_and_stops_the_run(self):
        entries = self.ask([("hotspot", "refuse one"), ("plan", "answer two")])
        self.assertEqual(len(entries), 1)
        self.assertEqual(entries[0]["status"], "failed")
        self.assertIn("Free usage limit reached", entries[0]["error"])

    def test_a_resumed_run_forks_after_its_last_answer(self):
        kept = [{"session_id": "ses_old", "assistant_uuid": "msg_9", "status": "answered"}]
        entries = self.ask([("plan", "answer two"), ("plan", "answer three")], kept=kept)
        first, second = self.calls()
        self.assertEqual(first["args"][-4:], ["--session", "ses_old", "--fork", "answer two"])
        self.assertNotIn("Opening.", first["args"][-1])
        self.assertEqual(second["args"][-3:], ["--session", "ses_old_fork", "answer three"])
        self.assertEqual(entries[1]["session_id"], "ses_old_fork")

    def test_a_route_s_provider_is_configured_with_its_key_only_in_the_environment(self):
        route = opencode_session.load_route(
            Path(__file__).resolve().parents[1]
            / "live_provider/opencode_meta_ember_agent_route_v1.json")
        self.assertEqual(route["model"], "meta/muse-ember-1.1")
        spec = opencode_session.Session(route["model"], self.temp, None,
                                        self.temp / "run-1.stream.jsonl", 60, route["provider"],
                                        "2999-12-31T23:59:59Z")
        with mock.patch.dict(os.environ, {"META_MODEL_API_KEY": "k3y"}):
            entries = opencode_session.ask_session(spec, [("hotspot", "answer one")], "", [])
        self.assertEqual(entries[0]["status"], "answered")
        call = self.calls()[0]
        self.assertIn("META_MODEL_API_KEY", call["env"])
        self.assertNotIn("k3y", call["config"])
        meta = json.loads(call["config"])["provider"]["meta"]
        self.assertEqual(meta["options"], {"baseURL": "https://api.meta.ai/v1",
                                           "apiKey": "{env:META_MODEL_API_KEY}"})
        self.assertIn("muse-ember-1.1", meta["models"])

    def test_no_turn_starts_once_the_free_window_has_ended(self):
        spec = opencode_session.Session("meta/muse-ember-1.1", self.temp, None,
                                        self.temp / "run-1.stream.jsonl", 60, None,
                                        "2026-01-01T00:00:00Z")
        entries = opencode_session.ask_session(spec, [("hotspot", "answer one")], "", [])
        self.assertEqual(entries[0]["status"], "failed")
        self.assertIn("was free until 2026-01-01T00:00:00Z", entries[0]["error"])
        self.assertFalse(self.log.exists())

    def test_a_route_naming_a_training_variant_is_refused(self):
        route = self.temp / "route.json"
        route.write_text(json.dumps({"runtime": "opencode",
                                     "model": "meta/muse-spark-1.3-contributor"}))
        with self.assertRaises(SystemExit) as refused:
            opencode_session.load_route(route)
        self.assertIn("may train on", str(refused.exception))


if __name__ == "__main__":
    unittest.main()
