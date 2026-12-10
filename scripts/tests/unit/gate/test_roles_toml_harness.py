"""Roles accept harnesses declared only by `adapter.toml` (RUST-91C rework).

Regression lock for the `dev_worktree` startup failure: with the claude/codex
`harness.py` ports deleted, `roles._validar` rejected every config declaring
them (`[roles.po] harness desconocido 'codex'`) and the whole Python
`dev_worktree` path died with exit 1 before argparse. The lock pins that a
family carrying only `adapter.toml` validates, while a family with neither
marker is still rejected and the `harness.py` behavior is unchanged.
"""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(SCRIPTS))

import core.roles as roles

ADAPTER_TOML = 'variables_sesion = ["FAKE_SESSION_ID"]\nejecutables = ["fake"]\n'
HARNESS_PY = "CAPACIDADES = frozenset()\n"


def adapters_dir(families: dict[str, dict[str, str]]) -> tempfile.TemporaryDirectory[str]:
    """Scratch adapters dir with `adapters/<family>/<file>` per family."""
    tmp = tempfile.TemporaryDirectory(prefix="roles-toml-")
    for family, files in families.items():
        base = Path(tmp.name) / family
        base.mkdir(parents=True)
        for name, text in files.items():
            (base / name).write_text(text, encoding="utf-8")
    return tmp


class TestRolesTomlHarness(unittest.TestCase):
    def test_toml_only_family_is_a_declared_port(self):
        with tempfile.TemporaryDirectory(prefix="roles-toml-") as raw:
            base = Path(raw) / "native"
            base.mkdir()
            (base / "adapter.toml").write_text(ADAPTER_TOML, encoding="utf-8")
            self.assertEqual(roles.harnesses_con_puerto_toml(raw), {"native"})
            self.assertEqual(roles.harnesses_conocidos(raw), set())

    def test_validar_accepts_toml_only_harness(self):
        tmp = adapters_dir({"native": {"adapter.toml": ADAPTER_TOML}})
        with mock.patch.object(
            roles._adapters, "dir_adapters", return_value=tmp.name
        ):
            checked = roles._validar(
                {"roles": {"po": {"buzon": "PM-x", "harness": "native"}}},
                "test",
            )
        tmp.cleanup()
        self.assertEqual(checked["po"]["harness"], "native")

    def test_validar_still_rejects_family_without_either_marker(self):
        tmp = adapters_dir({"bare": {}})
        with mock.patch.object(
            roles._adapters, "dir_adapters", return_value=tmp.name
        ):
            with self.assertRaises(ValueError):
                roles._validar(
                    {"roles": {"po": {"buzon": "PM-x", "harness": "bare"}}},
                    "test",
                )
        tmp.cleanup()

    def test_validar_keeps_accepting_harness_py_family(self):
        tmp = adapters_dir({"legacy": {"harness.py": HARNESS_PY}})
        with mock.patch.object(
            roles._adapters, "dir_adapters", return_value=tmp.name
        ):
            checked = roles._validar(
                {"roles": {"tecnica": {"buzon": "TEC-x", "harness": "legacy"}}},
                "test",
            )
        tmp.cleanup()
        self.assertEqual(checked["tecnica"]["harness"], "legacy")


if __name__ == "__main__":
    unittest.main()
