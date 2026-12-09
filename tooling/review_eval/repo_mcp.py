#!/usr/bin/env python3
"""A read-only MCP server (stdio) over a review's directories, for the
baseline arms on Mistral Vibe (vibe_session.py), whose built-in tools a
headless session cannot be restricted to reading.

  repo_mcp.py [--once DIR --ledger FILE] ROOT [ROOT ...]

Its tools are read, grep, glob, and list, like the Claude Code and OpenCode
baselines' own. A relative path is in the first root (the checkout); an
absolute one must be in a root (the report arm also gives EA's staged
scan). A path that leaves the roots, through `..` or a link, is refused,
and a search skips whatever is outside them and `.git`.

With --once, grep searches the files under DIR (EA's staged scan) at any
size, and a read of one whose lines were all returned before gets a short
note instead: a floor model re-paged EA's 2.1 MB report four times in one
answer, and Vibe cannot load a session that large to resume it. FILE keeps
the returned lines across the run's questions, each its own Vibe process.
"""

import fnmatch
import json
import os
import re
import sys
from pathlib import Path

READ_LINES = 2000
LINE_CHARACTERS = 2000
# About Claude Code's 25,000-token cap on one read.
READ_CHARACTERS = 100_000
GREP_MATCHES = 200
GREP_CHARACTERS = 300
GREP_FILE_BYTES = 2_000_000
GLOB_PATHS = 500
LIST_ENTRIES = 1000
SKIPPED = {".git"}

PATH = {"type": "string", "description": "A path in the repository, relative to its root, "
        "or absolute inside an allowed directory."}
TOOLS = [
    {"name": "read", "description": "Read a text file, with line numbers. Reads up to "
     f"{READ_LINES} lines and {READ_CHARACTERS} characters from `offset` (1-based); lines "
     f"over {LINE_CHARACTERS} characters are cut.",
     "inputSchema": {"type": "object", "required": ["path"], "properties": {
         "path": PATH, "offset": {"type": "integer", "minimum": 1},
         "limit": {"type": "integer", "minimum": 1}}}},
    {"name": "grep", "description": "Search file contents with a regular expression (Python "
     f"syntax); returns path:line:text, at most {GREP_MATCHES} matches.",
     "inputSchema": {"type": "object", "required": ["pattern"], "properties": {
         "pattern": {"type": "string"},
         "path": {**PATH, "description": "A file or directory to search; the repository if "
                  "omitted."},
         "glob": {"type": "string", "description": "Only files whose name or path matches, "
                  "e.g. *.rs or src/**/*.py."},
         "ignore_case": {"type": "boolean"}}}},
    {"name": "glob", "description": "Find files by a glob pattern such as **/*.rs; at most "
     f"{GLOB_PATHS} paths.",
     "inputSchema": {"type": "object", "required": ["pattern"], "properties": {
         "pattern": {"type": "string"},
         "path": {**PATH, "description": "The directory to search from; the repository if "
                  "omitted."}}}},
    {"name": "list", "description": "List a directory's entries; directories end in /.",
     "inputSchema": {"type": "object", "properties": {"path": PATH}}},
]


class Refused(Exception):
    """A call the server will not run; its message goes to the model."""


class Repository:
    def __init__(self, roots, once=None, ledger=None):
        self.roots = [Path(root).resolve() for root in roots]
        self.once = Path(once).resolve() if once else None
        self.ledger = Path(ledger) if ledger else None
        self.pages = json.loads(self.ledger.read_text()) \
            if self.ledger and self.ledger.exists() else {}

    def inside(self, path: Path) -> bool:
        return any(path == root or path.is_relative_to(root) for root in self.roots)

    def resolve(self, given: str | None) -> Path:
        base = self.roots[0]
        path = (base / (given or ".")).resolve()
        if not self.inside(path):
            raise Refused(f"{given} is outside the directories this server reads")
        if not path.exists():
            raise Refused(f"{given} does not exist")
        return path

    def shown(self, path: Path) -> str:
        """A path as the model gives it back: relative to the checkout, else
        absolute."""
        return str(path.relative_to(self.roots[0])) if path.is_relative_to(self.roots[0]) \
            else str(path)

    def files(self, start: Path):
        """The files under `start` that stay inside the roots, in order."""
        if start.is_file():
            yield start
            return
        for directory, names, files in os.walk(start):
            names[:] = sorted(name for name in names if name not in SKIPPED)
            for name in sorted(files):
                path = Path(directory) / name
                if path.is_file() and self.inside(path.resolve()):
                    yield path

    def read(self, path: str, offset: int = 1, limit: int = READ_LINES) -> str:
        file = self.resolve(path)
        if not file.is_file():
            raise Refused(f"{path} is not a file")
        lines = file.read_text(encoding="utf-8", errors="replace").splitlines()
        start = max(offset, 1) - 1
        end, size, shown = start, 0, []
        for number, line in enumerate(lines[start:start + min(max(limit, 1), READ_LINES)],
                                      start + 1):
            numbered = f"{number}\t{line[:LINE_CHARACTERS]}"
            size += len(numbered) + 1
            if shown and size > READ_CHARACTERS:
                break
            shown.append(numbered)
            end = number
        more = f"\n({len(lines) - end} more lines; read from offset {end + 1})" \
            if end < len(lines) else ""
        if shown and self.returned_before(file, start + 1, end):
            return (f"Lines {start + 1}-{end} of {path} were returned earlier in this session "
                    "and are unchanged; use that result, or grep the file for what you "
                    "need." + more)
        return ("\n".join(shown) if shown else f"(the file has {len(lines)} lines)") + more

    def scanned(self, file: Path) -> bool:
        """Whether a file is in EA's staged scan (--once), which grep searches
        whatever its size."""
        return self.once is not None and file.resolve().is_relative_to(self.once)

    def returned_before(self, file: Path, first: int, last: int) -> bool:
        """Whether lines first-last of a file under --once were all returned
        before; if not, records them as returned now."""
        if not self.scanned(file):
            return False
        spans = self.pages.setdefault(str(file), [])
        covered = set()
        for low, high in spans:
            covered.update(range(low, high + 1))
        if covered.issuperset(range(first, last + 1)):
            return True
        spans.append([first, last])
        if self.ledger:
            self.ledger.write_text(json.dumps(self.pages))
        return False

    def grep(self, pattern: str, path: str | None = None, glob: str | None = None,
             ignore_case: bool = False) -> str:
        try:
            expression = re.compile(pattern, re.IGNORECASE if ignore_case else 0)
        except re.error as error:
            raise Refused(f"the pattern is not a valid regular expression: {error}") from None
        found, skipped = [], []
        for file in self.files(self.resolve(path)):
            name = self.shown(file)
            if glob and not (fnmatch.fnmatch(file.name, glob) or fnmatch.fnmatch(name, glob)):
                continue
            if file.stat().st_size > GREP_FILE_BYTES and not self.scanned(file):
                skipped.append(name)
                continue
            data = file.read_bytes()
            if b"\0" in data[:8192]:
                continue
            for number, line in enumerate(data.decode("utf-8", "replace").splitlines(), 1):
                if expression.search(line):
                    found.append(f"{name}:{number}:{line.strip()[:GREP_CHARACTERS]}")
                    if len(found) > GREP_MATCHES:
                        return "\n".join(found[:GREP_MATCHES]) + \
                            f"\n(more than {GREP_MATCHES} matches; narrow the search)"
        note = f"\n(skipped {len(skipped)} files over {GREP_FILE_BYTES:,} bytes: " \
            f"{', '.join(skipped[:5])}{', ...' if len(skipped) > 5 else ''})" if skipped else ""
        return ("\n".join(found) or "no matches") + note

    def glob(self, pattern: str, path: str | None = None) -> str:
        start = self.resolve(path)
        found = sorted(self.shown(match) for match in start.glob(pattern)
                       if match.is_file() and self.inside(match.resolve())
                       and not SKIPPED & set(match.relative_to(start).parts))
        more = f"\n(more than {GLOB_PATHS} paths; narrow the pattern)" \
            if len(found) > GLOB_PATHS else ""
        return "\n".join(found[:GLOB_PATHS]) + more if found else "no files match"

    def list(self, path: str | None = None) -> str:
        directory = self.resolve(path)
        if not directory.is_dir():
            raise Refused(f"{path} is not a directory")
        entries = sorted(entry.name + ("/" if entry.is_dir() else "")
                         for entry in directory.iterdir() if entry.name not in SKIPPED)
        more = f"\n({len(entries) - LIST_ENTRIES} more)" if len(entries) > LIST_ENTRIES else ""
        return "\n".join(entries[:LIST_ENTRIES]) + more if entries else "(empty)"

    def call(self, name: str, arguments: dict) -> str:
        if name not in {tool["name"] for tool in TOOLS}:
            raise Refused(f"no tool {name}")
        try:
            return getattr(self, name)(**arguments)
        except TypeError as error:
            raise Refused(f"bad arguments: {error}") from None
        except (OSError, ValueError, NotImplementedError) as error:
            # An unreadable file, or a pattern pathlib refuses (an absolute one).
            raise Refused(str(error) or type(error).__name__) from None


def respond(repository: Repository, message: dict) -> dict | None:
    """The reply to one JSON-RPC message; none for a notification."""
    method, ident = message.get("method"), message.get("id")
    if ident is None:
        return None
    params = message.get("params") or {}
    if method == "initialize":
        result = {"protocolVersion": params.get("protocolVersion", "2025-06-18"),
                  "capabilities": {"tools": {}},
                  "serverInfo": {"name": "repo", "version": "1"}}
    elif method == "tools/list":
        result = {"tools": TOOLS}
    elif method == "tools/call":
        try:
            text = repository.call(params.get("name"), params.get("arguments") or {})
            result = {"content": [{"type": "text", "text": text}]}
        except Refused as refused:
            result = {"content": [{"type": "text", "text": str(refused)}], "isError": True}
    elif method == "ping":
        result = {}
    else:
        return {"jsonrpc": "2.0", "id": ident,
                "error": {"code": -32601, "message": f"no method {method}"}}
    return {"jsonrpc": "2.0", "id": ident, "result": result}


def main(argv=None) -> int:
    roots = list(argv if argv is not None else sys.argv[1:])
    options = {}
    while roots[:1] and roots[0] in ("--once", "--ledger") and len(roots) > 1:
        options[roots[0][2:]] = roots[1]
        del roots[:2]
    if not roots or ("once" in options) != ("ledger" in options):
        print("usage: repo_mcp.py [--once DIR --ledger FILE] ROOT [ROOT ...]", file=sys.stderr)
        return 2
    repository = Repository(roots, **options)
    for line in sys.stdin:
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        reply = respond(repository, message)
        if reply is not None:
            print(json.dumps(reply), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
