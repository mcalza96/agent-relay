"""PR-ATRASADA-SIN-REBOTE · el conflicto de texto sigue rechazando sin tocar main.

Con la fila de FILA-MERGE-ARBOL-EXACTO no hay regate ni camino por solape: la
PR atrasada limpia se fusiona y se prueba en F (cubierto en
`test_dev_worktree` y `test_fila_merge_arbol_exacto`). Con conflicto de texto
`_merge_pr` rechaza sin suite y sin empujar. Todo con dobles (protocolo-tests
M-49): ni git ni gh ni suites reales. Reales son `_merge_pr` y el registro en
`gates.jsonl`.
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import close as dw_cierre  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


class PrAtrasadaSinReboteTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        config_local(self.project).write_text(
            'gestion = "%s"\ngate = "python3 -m unittest"\nmerge_autoriza = ["po"]\n'
            % self.gestion)
        self.sha, self.g, self.main, self.nuevo = "a" * 40, "b" * 40, "c" * 40, "d" * 40

    def _filas(self):
        import core.config as gestion
        gem = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        return [json.loads(l) for l in gem.read_text(encoding="utf-8").splitlines()]

    def _dobles(self):
        """La fila doblada: el conflicto sale de `fila_merge.fusion`; el gate y el push son observables."""
        empujes = []
        parches = [
            patch.object(dw_cierre, "git", side_effect=lambda repo, *a: self.main),
            patch.object(dw_cierre, "_traer_revision", return_value=None),
            patch.object(dw_cierre, "_exigir_aprobacion", return_value=[]),
            patch.object(dw_cierre, "_candados_borrados", return_value=None),
            patch.object(dw_cierre, "_exigir_frontera", return_value=None),
            patch.object(dw_cierre.pr_mergeada, "_vista_pr",
                         return_value={"state": "OPEN", "headRefOid": self.sha}),
            patch.object(dw_cierre.fila_merge, "candado", return_value=contextlib.nullcontext()),
            patch.object(dw_cierre.fila_merge, "traer_main", return_value=self.main),
            patch.object(dw_cierre.fila_merge, "empujar",
                         side_effect=lambda project, f, main: empujes.append(f)),
            patch.object(dw_cierre.fila_merge, "confirmar"),
            patch.object(dw_cierre, "_actualizar_skill_instalada"),
        ]
        return parches, empujes

    def _mergear_manual(self, parches):
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            return dw_cierre._merge_pr(self.project, 1, lambda: self.sha, ticket="T-1",
                                       post_merge={"root": "r", "pm": "PM-x"})

    def test_manual_con_conflicto_rechaza_sin_mergear(self):
        # Candado 2: el conflicto de texto sigue rechazando por el camino manual, sin tocar main
        # (nada se empuja) y sin gastar suite.
        parches, empujes = self._dobles()
        parches += [
            patch.object(dw_cierre.fila_merge, "fusion",
                         side_effect=dw_cierre.fila_merge.Conflicto(
                             "el PR #1 atrasa origin/main con conflictos de texto: no se tocó main")),
            patch.object(dw_cierre, "gate", side_effect=AssertionError("conflicto: sin suite")),
        ]
        with self.assertRaisesRegex(ValueError, "conflictos de texto"):
            self._mergear_manual(parches)
        self.assertEqual(empujes, [])
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"]), ("error", "conflicto"))


if __name__ == "__main__":
    unittest.main()
