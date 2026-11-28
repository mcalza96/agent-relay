"""Candados SUITE-AL-MERGEAR: registrar-pr no corre suite, la completa corre en mergear.

- `_merge_pr` corre la completa una vez sobre el head revisado, con `etapa=
  "mergear"` (el reuso por árbol lo hace `gate()`); en rojo no llama a
  `_ejecutar_merge`, así que la PR vuelve sin mergearse.

Unitarios con dobles: ni git, gate ni red reales.
"""
import contextlib
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
from dw import cierre as dw_cierre  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from dw import registro as dw_registro  # noqa: E402

HEAD = "a" * 40
MAIN = "c" * 40


class MergeCompletaTest(unittest.TestCase):
    def _merge(self, *, gate_efecto=None):
        """`_merge_pr` al día con el gate y el merge doblados."""
        merges = []
        con_gate = patch.object(dw_cierre, "gate", side_effect=gate_efecto,
                                return_value=HEAD if gate_efecto is None else None)

        def ejecutar(project, number, head, main, candados_ok, **kw):
            merges.append((head, main))
            return "merge-oid", None

        with patch.object(dw_cierre.pr_mergeada, "_vista_pr",
                          return_value={"state": "OPEN"}), \
             patch.object(dw_cierre, "git", side_effect=lambda p, *a: MAIN), \
             patch.object(dw_cierre, "_traer_revision"), \
             patch.object(dw_cierre, "_ancestor", return_value=True), \
             con_gate as gate_mock, \
             patch.object(dw_cierre, "_ejecutar_merge", side_effect=ejecutar), \
             patch.object(dw_cierre, "_registrar_total"), \
             patch.object(dw_cierre, "_carga_1m", return_value=0.0):
            try:
                resultado = dw_cierre._merge_pr("/tmp/app", 7, lambda: HEAD, ticket="T-SUITE")
            except ValueError as exc:
                return exc, gate_mock, merges
        return resultado, gate_mock, merges

    def test_mergear_corre_la_completa_una_vez_sobre_el_head_revisado(self):
        # Rojo sin el fix: `_merge_pr` no corría ninguna suite. La completa va
        # en el chokepoint de merge, con `etapa="mergear"` para auditar la fila.
        sha, gate_mock, merges = self._merge()
        self.assertEqual(sha, "merge-oid")
        gate_mock.assert_called_once()
        args, kw = gate_mock.call_args
        self.assertEqual((args[1], kw.get("pr"), kw.get("gate_base"), kw.get("etapa")),
                         (HEAD, 7, MAIN, "mergear"))
        self.assertEqual(merges, [(HEAD, MAIN)])

    def test_completa_en_rojo_no_mergea_y_devuelve_la_pr(self):
        # La ValueError del gate sube al llamador (la PR vuelve al PM) y el
        # chokepoint de merge nunca se ejecuta.
        exc, gate_mock, merges = self._merge(
            gate_efecto=ValueError("gate en rojo: no se mergeó"))
        self.assertIsInstance(exc, ValueError)
        self.assertIn("gate en rojo", str(exc))
        gate_mock.assert_called_once()
        self.assertEqual(merges, [])


if __name__ == "__main__":
    unittest.main()
