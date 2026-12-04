"""RUST-31 red-without-fix detector: routing, authorization and identity live in the typed crate.

The bridges (`routing`, `to_owner`, `resuelto`) delegate pure decisions to
`relay notice`; `authorization.py`, `identity.py` and `in_progress.py` no
longer exist. On a base tree without this change both checks fail by
assertion (missing delegation, present modules), never by import or
attribute error.
"""
from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

import messaging.resuelto as resolved
import messaging.routing as routing
import messaging.to_owner as to_owner


class NoticeBridgeTest(unittest.TestCase):
    def test_bridges_delegate_to_notice(self):
        for module in (routing, to_owner, resolved):
            source = Path(module.__file__).read_text(encoding="utf-8")
            self.assertIn('llamar("notice"', source,
                          f"{module.__name__} must delegate to `relay notice`")

    def test_removed_modules_are_gone(self):
        for name in ("messaging.authorization", "messaging.identity",
                     "messaging.in_progress"):
            self.assertIsNone(importlib.util.find_spec(name),
                              f"{name} was removed (RUST-31)")


if __name__ == "__main__":
    unittest.main()
