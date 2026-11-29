"""SOLAPE-VIGENTE: solo un registro vigente (head registrado = head actual) bloquea por solape.

Sin esto, dos PRs que tocan el mismo archivo y quedaron con registros viejos se
rechazan entre sí para siempre (PR 422 ↔ 424, 2026-11-26).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from dw import registro as dw_registro  # noqa: E402
import pr_watch  # noqa: E402

VIEJO, ACTUAL, ATRASADO = "a" * 40, "b" * 40, "d" * 40


def _git(_project, *args):
    if args[0] == "merge-base":
        return "base"
    if args[0] == "diff":
        return "scripts/barrido.py\n"
    raise AssertionError(args)


def _ancestro(_project, older, newer):
    # El otro PR está al día solo si su head contiene a main.
    return older == "main" and newer != ATRASADO


class SolapeVigenteTest(unittest.TestCase):
    def _solape(self, registrado, otro_head=ACTUAL):
        with tempfile.TemporaryDirectory() as root:
            lanzar = Path(root) / ".lanzar"
            lanzar.mkdir()
            (lanzar / "OTRO.delivery").write_text(json.dumps(
                {"pr": 424, "status": "delivered", "linea": "tests", "pr_head": registrado}))
            with mock.patch.object(dw_registro, "git", side_effect=_git), \
                 mock.patch.object(dw_registro, "_traer_revision"), \
                 mock.patch.object(dw_registro, "_ancestor", side_effect=_ancestro), \
                 mock.patch.object(pr_watch, "pull_identity",
                                   return_value={"pr_head": otro_head}):
                return dw_registro._solapado_con_otro_pr(
                    root, {"linea": "panel-estilo"}, "/repo", 422, "c" * 40, "main")

    def test_registro_viejo_no_bloquea(self):
        self.assertIsNone(self._solape(VIEJO))

    def test_registro_vigente_bloquea(self):
        self.assertEqual(self._solape(ACTUAL), (424, ["scripts/barrido.py"]))

    def test_otro_pr_atrasado_no_bloquea(self):
        self.assertIsNone(self._solape(ATRASADO, otro_head=ATRASADO))

    def test_otro_pr_al_dia_bloquea(self):
        self.assertEqual(
            self._solape(ACTUAL, otro_head=ACTUAL), (424, ["scripts/barrido.py"]))


if __name__ == "__main__":
    unittest.main()
