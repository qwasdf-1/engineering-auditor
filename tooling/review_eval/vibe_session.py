"""The baseline arms' session on Mistral Vibe, for a model named
`vibe/<model>` as Vibe's model catalog names it
(`vibe/deepseek-v4-1-flash-1017`), on the operator's Mistral key in
MISTRAL_API_KEY.

Each question is one headless `vibe --prompt-file` turn in the repository's
checkout, resuming the run's session. Vibe offers its built-in tools whatever
its config says, so the session reads through repo_mcp.py instead, a
read-only MCP server whose read, grep, glob, and list tools are the only ones
allowed; the `ask` policy refuses every call to a built-in tool, which a
headless session cannot approve, and the opening ends by saying so in the
words arm 1 is told (TOOLS_NOTE, which baseline_arms.py adds to the
opening). A built-in tool that runs anyway fails the turn. The
session is otherwise restricted like the other runtimes': a cleared
environment, and a Vibe home whose whole config this writes, with no project
context, connectors, telemetry, or update checks. The report arm's server
also reads EA's staged scan.

Vibe cannot fork a session headless, so a resumed run continues its session
after the last answer: a refused turn's partial work, if any, stays in it,
and the record says the run was resumed. The session lives in the run's
Vibe home, kept beside its record for that.
"""

import json
import os
import subprocess
import sys
import threading
import time
from dataclasses import dataclass
from pathlib import Path

PREFIX = "vibe/"
SERVER = "repo"
TOOLS = ("read", "grep", "glob", "list")
LOGIN = "MISTRAL_API_KEY"
KEPT_ENVIRONMENT = ("HOME", "PATH", "USER", "LANG")
# Vibe's tool lookup lists the tools it offers and reads nothing.
TOOL_SEARCH = "search_tool_functions"
# The words arm 1's Vibe sessions are told too (agent/vibe.rs).
TOOLS_NOTE = ("Only the tools of this session's MCP server, named `mcp_<server>.<tool>`, "
              "work. The runtime's built-in `file_system.*` tools are disabled: every call to "
              "one is refused.\n\n")
SERVER_SCRIPT = Path(__file__).resolve().with_name("repo_mcp.py")


def binary() -> str:
    return os.environ.get("EA_VIBE_BIN", str(Path.home() / ".local" / "bin" / "vibe"))


def tool_names() -> list:
    return [f"{SERVER}_{tool}" for tool in TOOLS]


def config(roots: list, ea: Path | None = None, ledger: Path | None = None) -> str:
    """The session's whole Vibe config; with EA's staged scan, its files are
    returned once per run (repo_mcp.py --once)."""
    quote = json.dumps
    text = ("enable_update_checks = false\nenable_auto_update = false\n"
            "enable_telemetry = false\nenable_connectors = false\n"
            "include_project_context = false\nenable_background_processes = false\n"
            "enable_subagents = false\ndefault_approval_policy = \"ask\"\n"
            "outside_workdir = \"deny\"\n"
            f"enabled_tools = [{', '.join(quote(name) for name in tool_names())}]\n\n"
            "[session_logging]\ngenerate_titles = false\n")
    for name in tool_names():
        text += f"\n[tools.{name}]\npermission = \"always\"\n"
    once = ["--once", str(ea), "--ledger", str(ledger)] if ea else []
    roots = [*roots, *([ea] if ea else [])]
    arguments = ["-I", str(SERVER_SCRIPT), *once, *(str(root) for root in roots)]
    return text + (f"\n[[mcp_servers]]\nname = {quote(SERVER)}\ntransport = \"stdio\"\n"
                   f"command = {quote(sys.executable)}\n"
                   f"args = [{', '.join(quote(argument) for argument in arguments)}]\n"
                   "startup_timeout_sec = 60\ntool_timeout_sec = 300\n")


def turn_arguments(model: str, session: str | None, prompt: Path, out: Path,
                   seconds: int) -> list:
    """One turn's command line; Vibe takes the model for a new session only."""
    arguments = [binary(), "--prompt-file", str(prompt), "--output", "streaming",
                 "--approval-policy", "ask", "--trust", "--output-dir", str(out),
                 "--time-limit", str(seconds)]
    arguments += ["--resume", session] if session else ["--model", model.removeprefix(PREFIX)]
    for name in tool_names():
        arguments += ["--enabled-tools", name]
    return arguments


class Turn:
    """What one turn produced, from its streaming output and its export."""

    def __init__(self):
        self.messages = {}
        self.tool_calls = {}
        self.refused = {}
        self.foreign = []
        self.compactions = 0
        self.session_id = None

    def take(self, event: dict) -> bool:
        """Takes one event; false when a built-in tool ran."""
        self.session_id = event.get("sessionId") or self.session_id
        kind = event.get("type")
        if kind == "message" and event.get("role") == "assistant":
            text = "".join(part.get("text") or "" for part in event.get("content") or []
                           if part.get("type") == "text")
            self.messages.pop(event.get("id"), None)
            self.messages[event.get("id")] = text
        elif kind == "effect":
            name = (event.get("detail") or {}).get("toolName") or "?"
            status = (event.get("state") or {}).get("status")
            if status == "completed" and name != TOOL_SEARCH \
                    and name.removeprefix(f"mcp_{SERVER}.") not in TOOLS:
                self.foreign.append(name)
                return False
            counts = self.tool_calls if status == "completed" else \
                self.refused if status == "failed" else None
            if counts is not None:
                counts[name] = counts.get(name, 0) + 1
        elif "compact" in (kind or "") or "compact" in (event.get("title") or "").lower():
            self.compactions += 1
        return True

    def entry(self, kind: str, text: str, seconds: float, export: dict | None,
              stderr: str) -> dict:
        export = export or {}
        last = next(reversed(self.messages.items()), (None, ""))
        unconnected = [warning.get("message") for warning in export.get("warnings") or []
                       if warning.get("source") == "integrations_unavailable"]
        error = None
        if self.foreign:
            error = f"a built-in tool ran: {', '.join(self.foreign)}"
        elif unconnected:
            error = "; ".join(str(message) for message in unconnected)
        elif not export:
            error = stderr.strip()[-2000:] or "Vibe exited without its export"
        elif export.get("outcome") != "finished":
            detail = export.get("error") or export.get("stop_reason")
            error = f"{export.get('outcome')}: {json.dumps(detail) if isinstance(detail, dict) else detail}"
        answer = last[1].strip() if not error else ""
        status = "failed" if error else "answered" if answer else "unanswered"
        usage = export.get("usage") or {}
        cached = usage.get("cached_input_tokens", 0) or 0
        return {"kind": kind, "question": text, "status": status,
                "answer": answer if status == "answered" else None, "error": error,
                # Vibe counts cached input in input_tokens; the records count it apart.
                "usage": {"input_tokens": (usage.get("input_tokens", 0) or 0) - cached,
                          "cache_creation_input_tokens": 0, "cache_read_input_tokens": cached,
                          "output_tokens": usage.get("output_tokens", 0) or 0},
                "cost_usd": export.get("cost_usd"), "turns": export.get("steps"),
                "tool_calls": self.tool_calls, "refused_tool_calls": self.refused,
                "compactions": self.compactions, "seconds": round(seconds, 1),
                "session_id": export.get("session_id") or self.session_id,
                "assistant_uuid": last[0]}


@dataclass(frozen=True)
class Session:
    """Where and how a run's session is asked: the model, the checkout, EA's
    staged scan (the report arm), the stream to log to, and each turn's limit."""
    model: str
    cwd: Path
    ea: Path | None
    stream: Path
    seconds: int


def run_files(stream: Path) -> tuple:
    """The run's Vibe home, kept across its attempts, and this attempt's
    directory of turn files."""
    run = stream.name.split(".")[0]
    return stream.with_name(f"{run}.vibe-home"), stream.with_name(
        stream.name.removesuffix(".stream.jsonl") + ".vibe-turns")


def ask_session(spec: Session, asked: list, first: str, kept: list) -> list:
    """Asks the questions in turn, continuing one session (after `kept`);
    returns one entry each."""
    login = os.environ.get(LOGIN)
    if not login:
        raise SystemExit(f"Vibe needs the operator's Mistral key in {LOGIN}")
    home, turns = run_files(spec.stream)
    home.mkdir(parents=True, exist_ok=True)
    turns.mkdir(parents=True, exist_ok=True)
    (home / "config.toml").write_text(
        config([spec.cwd], spec.ea, home / "repo_mcp.returned.json"), encoding="utf-8")
    env = {name: os.environ[name] for name in KEPT_ENVIRONMENT if name in os.environ}
    env.update({"VIBE_HOME": str(home), LOGIN: login})
    session = kept[-1]["session_id"] if kept else None
    entries = []
    with open(spec.stream, "a", encoding="utf-8") as log:
        for index, (kind, text) in enumerate(asked):
            number = len(kept) + index + 1
            prompt, out = turns / f"question-{number}.md", turns / f"question-{number}"
            prompt.write_text((first if index == 0 else "") + text, encoding="utf-8")
            stderr_path = turns / f"question-{number}.stderr.log"
            turn, started = Turn(), time.monotonic()
            with open(stderr_path, "w", encoding="utf-8") as errors, \
                    subprocess.Popen(turn_arguments(spec.model, session, prompt, out,
                                                     spec.seconds),
                                     cwd=spec.cwd, env=env, text=True, stdin=subprocess.DEVNULL,
                                     stdout=subprocess.PIPE, stderr=errors) as process:
                # Vibe stops itself at the limit and writes its export; this is
                # for a Vibe that does not.
                timer = threading.Timer(spec.seconds + 120, process.kill)
                timer.start()
                try:
                    for line in process.stdout:
                        log.write(line)
                        log.flush()
                        try:
                            event = json.loads(line)
                        except json.JSONDecodeError:
                            continue
                        if not turn.take(event):
                            process.kill()
                            break
                    process.wait(timeout=60)
                except subprocess.TimeoutExpired:
                    process.kill()
                finally:
                    timer.cancel()
            try:
                export = json.loads((out / "export.json").read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError):
                export = None
            stderr = stderr_path.read_text(encoding="utf-8", errors="replace")
            entries.append(turn.entry(kind, text, time.monotonic() - started, export, stderr))
            session = entries[-1]["session_id"] or session
            if entries[-1]["status"] != "answered":
                break
    return entries
