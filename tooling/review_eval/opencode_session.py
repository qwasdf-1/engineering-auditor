"""The baseline arms' session on OpenCode, for a model named `provider/model`
(`opencode/deepseek-v4.1-flash-free`).

Each question is one `opencode run --standalone --format json` turn in the
repository's checkout, continuing the run's session. The session is
restricted like the Claude Code one: a cleared environment, no project or
user config, instructions, or Claude Code files, and an agent whose only
tools are OpenCode's read, grep, glob, and list, with every other permission
denied. The report arm may also read EA's staged scan, outside the checkout.

A resumed run forks the session after its last answered turn: OpenCode
forks a whole session, so a refused turn's partial work, if any, stays in
the fork, and the record says the run was resumed.

OpenCode retries a provider's transient refusal (an overloaded service) by
itself; a turn that still ends with an answer is answered, and its record
counts the retries. An error event, or an exit without an answer, fails it.
"""

import json
import os
import subprocess
import threading
import time
from dataclasses import dataclass
from pathlib import Path

TOOLS = ("read", "grep", "glob", "list")
AGENT = "baseline"
KEPT_ENVIRONMENT = ("HOME", "PATH", "USER", "LANG")
DISABLED = ("OPENCODE_DISABLE_PROJECT_CONFIG", "OPENCODE_DISABLE_CLAUDE_CODE",
            "OPENCODE_DISABLE_AUTOUPDATE")


def binary() -> str:
    return os.environ.get("EA_OPENCODE_BIN", str(Path.home() / ".opencode" / "bin" / "opencode"))


def config(ea: Path | None) -> dict:
    """The whole configuration: the read-only agent, and EA's scan readable
    for the report arm."""
    permission = {"*": "deny", **{tool: "allow" for tool in TOOLS}}
    # A pattern for the directory itself, for listing it, and for what is in it.
    permission["external_directory"] = {str(ea): "allow", f"{ea}/**": "allow"} if ea else "deny"
    return {"$schema": "https://opencode.ai/config.json", "autoupdate": False,
            "share": "disabled", "snapshot": False, "instructions": [],
            "agent": {AGENT: {"mode": "primary", "description": "Read-only reviewer",
                              "tools": {"*": False, **{tool: True for tool in TOOLS}},
                              "permission": permission}}}


def environment(config_dir: Path, ea: Path | None) -> dict:
    kept = {name: os.environ[name] for name in KEPT_ENVIRONMENT if name in os.environ}
    return {**kept, **{name: "1" for name in DISABLED}, "XDG_CONFIG_HOME": str(config_dir),
            "OPENCODE_CONFIG_CONTENT": json.dumps(config(ea))}


def turn_arguments(model: str, session: str | None, fork: bool, text: str) -> list:
    return [binary(), "run", "--standalone", "--format", "json", "--archived",
            "--agent", AGENT, "--model", model,
            *(["--session", session] if session else []), *(["--fork"] if fork else []), text]


class Turn:
    """What one `opencode run` turn produced, read from its JSON events."""

    def __init__(self):
        self.session_id = None
        self.message_id = None
        self.tool_calls = {}
        self.texts = {}
        self.usage = {"input_tokens": 0, "cache_creation_input_tokens": 0,
                      "cache_read_input_tokens": 0, "output_tokens": 0}
        self.cost = 0.0
        self.steps = 0
        self.compactions = 0
        self.stopped = False
        self.errors = []
        self.retries = 0

    def take(self, event: dict) -> None:
        self.session_id = event.get("sessionID") or self.session_id
        part = event.get("part") or {}
        kind = event.get("type")
        if kind == "retry":
            self.retries += 1
        elif kind == "error" or "error" in event:
            self.errors.append(json.dumps(event.get("error", event))[:2000])
        elif kind == "text":
            self.texts.setdefault(part.get("messageID"), []).append(part.get("text") or "")
        elif kind == "tool_use":
            name = part.get("tool", "?")
            self.tool_calls[name] = self.tool_calls.get(name, 0) + 1
        elif kind == "step_finish":
            self.steps += 1
            tokens = part.get("tokens") or {}
            cache = tokens.get("cache") or {}
            self.usage["input_tokens"] += tokens.get("input", 0) or 0
            self.usage["output_tokens"] += (tokens.get("output", 0) or 0) + (tokens.get("reasoning", 0) or 0)
            self.usage["cache_read_input_tokens"] += cache.get("read", 0) or 0
            self.usage["cache_creation_input_tokens"] += cache.get("write", 0) or 0
            self.cost += part.get("cost", 0) or 0
            self.stopped = part.get("reason") == "stop"
            self.message_id = part.get("messageID") or self.message_id
        elif "compact" in (kind or "") or "compact" in (part.get("type") or ""):
            self.compactions += 1

    def entry(self, kind: str, text: str, seconds: float, code: int | None, stderr: str) -> dict:
        answer = "".join(self.texts.get(self.message_id, [])).strip() if self.stopped else ""
        failed = not answer and (bool(self.errors) or code not in (0, None))
        status = "failed" if failed else "answered" if answer else "unanswered"
        error = "\n".join(self.errors) or (stderr.strip()[-2000:] if failed else None)
        return {"kind": kind, "question": text, "status": status,
                "answer": answer if status == "answered" else None,
                "error": error if failed else None, "usage": self.usage,
                "cost_usd": round(self.cost, 6), "turns": self.steps,
                "tool_calls": self.tool_calls, "compactions": self.compactions,
                "retries": self.retries, "seconds": round(seconds, 1), "session_id": self.session_id,
                "assistant_uuid": self.message_id}


@dataclass(frozen=True)
class Session:
    """Where and how a run's session is asked: the model, the checkout, EA's
    staged scan (the report arm), the stream to log to, and each turn's limit."""
    model: str
    cwd: Path
    ea: Path | None
    stream: Path
    seconds: int


def ask_session(spec: Session, asked: list, first: str, kept: list) -> list:
    """Asks the questions in turn, continuing (or forking, after `kept`) one
    session; returns one entry each."""
    stream = spec.stream
    config_dir = stream.with_suffix(".opencode-config")
    config_dir.mkdir(parents=True, exist_ok=True)
    env = environment(config_dir, spec.ea)
    session = kept[-1]["session_id"] if kept else None
    fork = bool(kept)
    entries = []
    with open(stream, "a", encoding="utf-8") as log, \
            open(stream.with_suffix(".stderr.log"), "a", encoding="utf-8") as errors:
        for index, (kind, text) in enumerate(asked):
            message = (first if index == 0 else "") + text
            turn, started, code = Turn(), time.monotonic(), None
            errors.flush()
            mark = errors.tell()
            with subprocess.Popen(turn_arguments(spec.model, session, fork, message), cwd=spec.cwd,
                                  env=env, text=True, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=errors) as process:
                timer = threading.Timer(spec.seconds, process.kill)
                timer.start()
                try:
                    for line in process.stdout:
                        log.write(line)
                        log.flush()
                        try:
                            turn.take(json.loads(line))
                        except json.JSONDecodeError:
                            pass
                    code = process.wait(timeout=60)
                except subprocess.TimeoutExpired:
                    process.kill()
                finally:
                    timer.cancel()
            with open(errors.name, encoding="utf-8", errors="replace") as written:
                written.seek(mark)
                stderr = written.read()
            entries.append(turn.entry(kind, text, time.monotonic() - started, code, stderr))
            session, fork = turn.session_id or session, False
            if entries[-1]["status"] != "answered":
                break
    return entries
