#!/usr/bin/env python3
"""SKILL-AL-DIA-TRAS-MERGE (a'): el atajo `ya_mergeada` instala la skill.

`mergear --pr N` sobre una PR ya mergeada toma el atajo y no pasa por
`_merge_pr`, así que hoy no llama a `_actualizar_skill_instalada` (que sí corre
en el post-merge normal). Este candado exige que el atajo lo llame una vez,
antes de `_cerrar_merge_pedido`. Todo con dobles, sin git, red ni forja.
"""
import json
import os
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import MagicMock, patch

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

from dw import cierre as dw_cierre  # noqa: E402


class MergearAtajoInstalaSkillTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = os.path.join(temp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        self.entrada = {"project": "/proj", "pm": "PM-x", "ticket": "T-1"}
        self.orden = []
        self.skill = MagicMock(side_effect=lambda *a, **k: self.orden.append("skill"))
        self.cerrar = MagicMock(side_effect=lambda *a, **k: self.orden.append("cerrar") or {})
        self.merge_pr = MagicMock(side_effect=lambda *a, **k: self.orden.append("merge"))
        parches = [
            patch.object(dw_cierre.pr_mergeada, "_puerta_mergear",
                         return_value="f" * 40),
            patch.object(dw_cierre, "_entry", return_value=self.entrada),
            patch.object(dw_cierre, "receipt", return_value=SimpleNamespace(
                read_text=lambda: json.dumps({"pr": 42}))),
            patch.object(dw_cierre, "_registrar_candados_ok", return_value=None),
            patch.object(dw_cierre, "_actualizar_skill_instalada", self.skill),
            patch.object(dw_cierre, "_cerrar_merge_pedido", self.cerrar),
            patch.object(dw_cierre, "_merge_pr", self.merge_pr),
            patch.object(dw_cierre, "_rechazo_merge", MagicMock()),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def test_atajo_ya_mergeada_instala_la_skill_antes_de_cerrar(self):
        dw_cierre.mergear(self.root, "REQ-1", 42, "db")

        self.skill.assert_called_once_with(self.root, "PM-x",
                                           ticket="T-1", pr=42)
        self.cerrar.assert_called_once()
        self.merge_pr.assert_not_called()
        self.assertEqual(self.orden, ["skill", "cerrar"])


if __name__ == "__main__":
    unittest.main()
