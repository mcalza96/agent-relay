"""Owner-away window: the PO lands a fix alone only while the owner left it open."""
from datetime import datetime, timedelta
from pathlib import Path
import tempfile
import unittest

from worktree import away

NOW = datetime(2026, 12, 5, 23, 0).astimezone()
PR = {"headRefName": "claude/FIX", "body": "...\n"}
SWAP = {**PR, "body": "Replacement: scripts/tests/t.py::T.test_new\n"}
SHRINKS = (-1, 5)  # code shrinks, tests may grow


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
            (True, PR, [], "claude", "adds Python", (4, 0)),
            (True, PR, [], "claude", "adds Python", (0, 1)),
            (True, PR, ["a.py:3"], "claude", "without replacement"),
        ]
        for is_open, pr, removed, mailbox, expected, *net in cases:
            with self.subTest(expected=expected):
                away._window_file(self.inbox).unlink(missing_ok=True)
                if is_open:
                    away.open_window(self.inbox, "07:40", NOW)
                self.assertIn(expected, away.refusal(self.inbox, pr, removed, mailbox, "claude", NOW, lambda ref: True,
                                                        net=net[0] if net else SHRINKS) or "")
        self.assertIsNone(away.refusal(self.inbox, PR, [], "claude", "claude", NOW, net=SHRINKS))  # tests grow, code shrinks
        self.assertIsNone(away.refusal(self.inbox, SWAP, ["a.py:3"], "claude", "claude", NOW, lambda ref: True, net=SHRINKS))
        self.assertIn("not found at head", away.refusal(self.inbox, SWAP, ["a.py:3"], "claude", "claude", NOW, net=SHRINKS) or "")

    def test_net_is_measured_from_the_diff(self):
        numstat = "10\t11\tscripts/a.py\n9\t4\tscripts/tests/t.py\n50\t0\tcrates/x.rs\n-\t-\tbin.png\n"
        self.assertEqual(away.python_net(numstat), (-1, 5))


if __name__ == "__main__":
    unittest.main()
