"""The baseline arms' session on Claude Code (baseline_arms.py): one
`claude -p` session in the repository's checkout, restricted to Read, Grep,
and Glob, with no user or project settings, instructions, or memory, and a
cleared environment. Each question is one user message; a resumed run forks
the session at its last answer.
"""

import json
import os
import queue
import subprocess
import threading
import time
import uuid
from pathlib import Path

TOOLS = "Read,Grep,Glob"
KEPT_ENVIRONMENT = ("HOME", "PATH", "USER", "LANG")
QUESTION_SECONDS = 1800


def command(model: str, ea: Path | None, tools: str = TOOLS, allowed: str = TOOLS,
            session: list | None = None) -> list:
    """The session's command line; `session` keeps the session to resume it
    (from `session_arguments`), otherwise it is not kept."""
    arguments = ["claude", "-p", "--restricted", "--tools", tools, "--strict-mcp-config",
                 "--allowedTools", allowed, "--permission-prompts", "none",
                 *(session or ["--no-session-persistence"]), "--input-format", "stream-json",
                 "--output-format", "stream-json", "--verbose", "--model", model]
    return arguments + (["--add-dir", str(ea)] if ea else [])


def session_arguments(kept: list) -> list:
    """Forks the session at the last kept answer, or starts a new kept one."""
    if kept:
        return ["--resume", kept[-1]["session_id"], "--fork-session",
                "--resume-session-at", kept[-1]["assistant_uuid"]]
    return ["--session-id", str(uuid.uuid4())]


def user_message(text: str) -> str:
    return json.dumps({"type": "user", "message": {"role": "user", "content": text}}) + "\n"


class Turn:
    """What one question's turn produced, read from the session's events."""

    def __init__(self):
        self.tool_calls = {}
        self.compactions = 0
        self.result = None
        self.session_id = None
        self.assistant_uuid = None

    def take(self, event: dict) -> bool:
        """Takes one event; true when the turn has its result."""
        kind = event.get("type")
        self.session_id = event.get("session_id") or self.session_id
        if kind == "assistant":
            self.assistant_uuid = event.get("uuid") or self.assistant_uuid
            for block in event.get("message", {}).get("content", []):
                if block.get("type") == "tool_use":
                    name = block.get("name", "?")
                    self.tool_calls[name] = self.tool_calls.get(name, 0) + 1
        elif kind == "system" and event.get("subtype") == "compact_boundary":
            self.compactions += 1
        elif kind == "result":
            self.result = event
            return True
        return False

    def entry(self, kind: str, text: str, seconds: float) -> dict:
        result = self.result or {}
        # A refused turn (a usage limit, an API error) still ends in a "success"
        # result, flagged is_error, whose text is the error; it is no answer.
        failed = bool(result) and (result.get("is_error") or result.get("subtype") != "success")
        status = "failed" if failed else "answered" if result else "unanswered"
        return {"kind": kind, "question": text, "status": status,
                "answer": result.get("result") if status == "answered" else None,
                "error": result.get("result") if failed else None, "usage": result.get("usage"),
                "cost_usd": result.get("total_cost_usd"), "turns": result.get("num_turns"),
                "tool_calls": self.tool_calls, "compactions": self.compactions,
                "seconds": round(seconds, 1), "session_id": self.session_id,
                "assistant_uuid": self.assistant_uuid}


def ask_session(arguments: list, cwd: Path, asked: list, first: str, stream: Path) -> list:
    """Asks the questions in turn in one session; returns one entry each."""
    environment = {name: os.environ[name] for name in KEPT_ENVIRONMENT if name in os.environ}
    process = subprocess.Popen(arguments, cwd=cwd, env=environment, text=True,
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=open(stream.with_suffix(".stderr.log"), "w"))
    events = queue.Queue()

    def read():
        with open(stream, "w", encoding="utf-8") as log:
            for line in process.stdout:
                log.write(line)
                log.flush()
                try:
                    events.put(json.loads(line))
                except json.JSONDecodeError:
                    continue
        events.put(None)

    threading.Thread(target=read, daemon=True).start()
    entries = []
    try:
        for index, (kind, text) in enumerate(asked):
            turn = Turn()
            started = time.monotonic()
            process.stdin.write(user_message((first if index == 0 else "") + text))
            process.stdin.flush()
            ended = False
            while not ended:
                left = QUESTION_SECONDS - (time.monotonic() - started)
                try:
                    event = events.get(timeout=max(left, 0.1))
                except queue.Empty:
                    break
                if event is None:
                    break
                ended = turn.take(event)
            entries.append(turn.entry(kind, text, time.monotonic() - started))
            if entries[-1]["status"] != "answered":
                break
    finally:
        try:
            process.stdin.close()
        except OSError:
            pass
        try:
            process.wait(timeout=60)
        except subprocess.TimeoutExpired:
            process.kill()
    return entries
