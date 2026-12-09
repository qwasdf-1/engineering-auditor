import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from tooling.review_eval import repo_mcp
from tooling.review_eval.repo_mcp import Refused, Repository


class RepoMcpTest(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp()).resolve()
        self.checkout = self.temp / "checkout"
        (self.checkout / "src").mkdir(parents=True)
        (self.checkout / "src" / "lib.rs").write_text("fn one() {}\nfn two() {}\n")
        (self.checkout / "README.md").write_text("Docs mention fn here\n")
        (self.checkout / ".git").mkdir()
        (self.checkout / ".git" / "config").write_text("fn in git\n")
        (self.checkout / "blob.bin").write_bytes(b"fn\0binary")
        self.ea = self.temp / "ea"
        self.ea.mkdir()
        (self.ea / "report.md").write_text("EA's digest\n")
        self.secret = self.temp / "secret.txt"
        self.secret.write_text("fn secret\n")
        (self.checkout / "leak.txt").symlink_to(self.secret)
        self.repository = Repository([self.checkout, self.ea])

    def test_reads_numbered_lines_from_an_offset(self):
        self.assertEqual(self.repository.read("src/lib.rs"), "1\tfn one() {}\n2\tfn two() {}")
        self.assertEqual(self.repository.read("src/lib.rs", offset=2), "2\tfn two() {}")
        self.assertIn("1 more lines; read from offset 2",
                      self.repository.read("src/lib.rs", limit=1))
        self.assertEqual(self.repository.read(str(self.ea / "report.md")), "1\tEA's digest")

    def test_a_read_stops_at_its_character_cap_on_a_line_boundary(self):
        line = "x" * (repo_mcp.LINE_CHARACTERS + 50)
        (self.checkout / "wide.txt").write_text((line + "\n") * 100)
        read = self.repository.read("wide.txt")
        shown = read.splitlines()[:-1]
        self.assertLessEqual(len(read), repo_mcp.READ_CHARACTERS + 100)
        self.assertTrue(all(len(row.split("\t")[1]) == repo_mcp.LINE_CHARACTERS for row in shown))
        self.assertIn(f"read from offset {len(shown) + 1})", read)

    def test_a_scan_page_is_returned_once_across_the_run_s_processes(self):
        (self.ea / "report.md").write_text("".join(f"row {n}\n" for n in range(1, 11)))
        report, ledger = str(self.ea / "report.md"), self.temp / "returned.json"
        first = Repository([self.checkout, self.ea], once=self.ea, ledger=ledger)
        self.assertIn("1\trow 1", first.read(report, limit=4))
        self.assertIn("5\trow 5", first.read(report, offset=5, limit=4))
        again = Repository([self.checkout, self.ea], once=self.ea, ledger=ledger)
        note = again.read(report, offset=2, limit=6)
        self.assertTrue(note.startswith(f"Lines 2-7 of {report} were returned earlier"), note)
        self.assertIn("read from offset 8", note)
        self.assertIn("10\trow 10", again.read(report, offset=5, limit=6))
        self.assertIn("1\tfn one() {}", again.read("src/lib.rs"))
        self.assertIn("1\tfn one() {}", again.read("src/lib.rs"))

    def test_grep_names_a_file_too_big_to_search_unless_it_is_in_the_scan(self):
        big = "fn big\n" * (repo_mcp.GREP_FILE_BYTES // 7 + 1)
        (self.checkout / "big.txt").write_text(big)
        (self.ea / "report.md").write_text(big)
        self.assertEqual(self.repository.grep("fn big"),
                         f"no matches\n(skipped 1 files over {repo_mcp.GREP_FILE_BYTES:,} "
                         "bytes: big.txt)")
        scan = Repository([self.checkout, self.ea], once=self.ea)
        self.assertIn(f"{self.ea / 'report.md'}:1:fn big", scan.grep("fn big", path=str(self.ea)))

    def test_nothing_outside_the_roots_is_read(self):
        for path in ("../secret.txt", str(self.secret), "leak.txt", "/etc/passwd"):
            with self.assertRaises(Refused, msg=path):
                self.repository.read(path)
        with self.assertRaises(Refused):
            self.repository.list("..")
        with self.assertRaises(Refused):
            self.repository.grep("fn", path="..")

    def test_searches_skip_git_binaries_and_what_is_outside(self):
        found = self.repository.grep("fn")
        self.assertEqual(found.splitlines(), ["README.md:1:Docs mention fn here",
                                              "src/lib.rs:1:fn one() {}",
                                              "src/lib.rs:2:fn two() {}"])
        self.assertEqual(self.repository.grep("FN TWO", ignore_case=True),
                         "src/lib.rs:2:fn two() {}")
        self.assertEqual(self.repository.grep("fn", glob="*.md"), "README.md:1:Docs mention fn here")
        self.assertEqual(self.repository.grep("digest", path=str(self.ea)),
                         f"{self.ea / 'report.md'}:1:EA's digest")
        self.assertEqual(self.repository.glob("**/*"),
                         "README.md\nblob.bin\nsrc/lib.rs")
        self.assertEqual(self.repository.list(), "README.md\nblob.bin\nleak.txt\nsrc/")

    def test_a_bad_call_is_an_error_result_not_a_crash(self):
        def call(name, arguments):
            return repo_mcp.respond(self.repository, {"jsonrpc": "2.0", "id": 1,
                                                      "method": "tools/call",
                                                      "params": {"name": name,
                                                                 "arguments": arguments}})
        for name, arguments in (("read", {"path": "../secret.txt"}), ("grep", {"pattern": "("}),
                                ("read", {"paht": "x"}), ("write", {"path": "x"}),
                                ("glob", {"pattern": "/etc/*"})):
            result = call(name, arguments)["result"]
            self.assertTrue(result["isError"], (name, arguments))
            self.assertNotIn("fn secret", result["content"][0]["text"])

    def test_speaks_mcp_over_stdio(self):
        messages = [{"jsonrpc": "2.0", "id": 1, "method": "initialize",
                     "params": {"protocolVersion": "2025-06-18"}},
                    {"jsonrpc": "2.0", "method": "notifications/initialized"},
                    {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
                    {"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                     "params": {"name": "read", "arguments": {"path": "src/lib.rs"}}}]
        done = subprocess.run([sys.executable, "-I", repo_mcp.__file__, str(self.checkout)],
                              input="".join(json.dumps(m) + "\n" for m in messages),
                              capture_output=True, text=True, check=True, timeout=30,
                              env={"PATH": os.environ.get("PATH", "")})
        replies = [json.loads(line) for line in done.stdout.splitlines()]
        self.assertEqual([reply["id"] for reply in replies], [1, 2, 3])
        self.assertEqual(replies[0]["result"]["protocolVersion"], "2025-06-18")
        self.assertEqual([tool["name"] for tool in replies[1]["result"]["tools"]],
                         ["read", "grep", "glob", "list"])
        self.assertEqual(replies[2]["result"]["content"][0]["text"],
                         "1\tfn one() {}\n2\tfn two() {}")


if __name__ == "__main__":
    unittest.main()
