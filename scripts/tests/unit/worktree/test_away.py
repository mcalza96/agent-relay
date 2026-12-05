"""Owner-away window: the PO lands a fix alone only while the owner left it open."""
from datetime import datetime, timedelta
from pathlib import Path
import subprocess
import tempfile
import unittest

from worktree import away

NOW = datetime(2026, 12, 5, 23, 0).astimezone()
PR = {"headRefName": "claude/FIX", "body": "...\nNeto: Python código +10 −11 (net −1), tests +9 −4 (net +5), Rust 0\n"}
SWAP = {**PR, "body": PR["body"] + "Replacement: scripts/tests/t.py::T.test_new\n"}


class AwayTest(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.inbox = Path(self._tmp.name) / "inbox"
        self.inbox.mkdir()

    def tearDown(self):
        self._tmp.cleanup()

    def test_window_expires_on_its_own_next_day(self):
        end = away.open_window(self.inbox, "07:40", NOW)
        self.assertEqual(end - NOW, timedelta(hours=8, minutes=40))
        self.assertEqual(away.open_until(self.inbox, NOW), end)
        self.assertIsNone(away.open_until(self.inbox, end))

    def test_each_missing_condition_refuses_by_name(self):
        cases = [
            (False, PR, [], "claude", "away window closed"),
            (True, PR, [], "PM-rust", "only the PO"),
            (True, {**PR, "headRefName": "dev/X"}, [], "claude", "not claude/*"),
            (True, {**PR, "body": "no net line"}, [], "claude", "lacks the line"),
            (True, {**PR, "body": "Neto: Python código +4, tests 0"}, [], "claude", "adds Python"),
            (True, {**PR, "body": "Neto: Python código +3 −3 (net 0), tests +1"}, [], "claude", "adds Python"),
            (True, PR, ["a.py:3"], "claude", "without replacement"),
        ]
        for is_open, pr, removed, mailbox, expected in cases:
            with self.subTest(expected=expected):
                away._window_file(self.inbox).unlink(missing_ok=True)
                if is_open:
                    away.open_window(self.inbox, "07:40", NOW)
                self.assertIn(expected, away.refusal(self.inbox, pr, removed, mailbox, "claude", NOW, lambda ref: True) or "")
        self.assertIsNone(away.refusal(self.inbox, PR, [], "claude", "claude", NOW))  # tests grow, code shrinks
        self.assertIsNone(away.refusal(self.inbox, SWAP, ["a.py:3"], "claude", "claude", NOW, lambda ref: True))
        self.assertIn("not found at head", away.refusal(self.inbox, SWAP, ["a.py:3"], "claude", "claude", NOW) or "")

    def test_a_replacement_in_any_language_is_found_at_head(self):
        repo = Path(self._tmp.name) / "repo"
        files = {"tests/t.py": "class T:\n    def test_new(self): pass\n",
                 "crates/x/tests/w.rs": "#[test]\nfn verdict_is_merged() {}\n",
                 "web/a.test.ts": "it('keeps_the_line', () => {})\n"}
        for rel, text in files.items():
            (repo / rel).parent.mkdir(parents=True, exist_ok=True)
            (repo / rel).write_text(text)
        for args in (["init", "-q"], ["add", "-A"], ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"]):
            subprocess.run(["git", *args], cwd=repo, check=True)
        for ref in ("tests/t.py::T.test_new", "crates/x/tests/w.rs::verdict_is_merged",
                    "crates/x/tests/w.rs::w::verdict_is_merged", "web/a.test.ts::keeps_the_line"):
            self.assertTrue(away.defined_at(str(repo), "HEAD", ref), ref)
        for ref in ("tests/t.py::T.test_gone", "crates/x/tests/w.rs::verdict", "web/b.test.ts::keeps_the_line", "::x"):
            self.assertFalse(away.defined_at(str(repo), "HEAD", ref), ref)


if __name__ == "__main__":
    unittest.main()
