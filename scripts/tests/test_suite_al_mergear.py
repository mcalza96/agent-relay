"""Candados SUITE-AL-MERGEAR: registrar-pr no corre suite, la completa corre en mergear.

- `_merge_pr` corre la completa una vez sobre la fusión F del head revisado, con `etapa=
  "mergear"` (el reuso por árbol lo hace `gate()`); en rojo no empuja F,
  así que la PR vuelve sin mergearse.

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
FUSION = "f" * 40


class MergeCompletaTest(unittest.TestCase):
    def _merge(self, *, gate_efecto=None):
        """`_merge_pr` con la fila doblada: el gate y el push de F son los puntos que se observan."""
        empujes = []
        con_gate = patch.object(dw_cierre, "gate", side_effect=gate_efecto,
                                return_value=FUSION if gate_efecto is None else None)
        with patch.object(dw_cierre.pr_mergeada, "_vista_pr",
                          return_value={"state": "OPEN", "headRefOid": HEAD}), \
             patch.object(dw_cierre, "git", side_effect=lambda p, *a: MAIN), \
             patch.object(dw_cierre, "_traer_revision"), \
             patch.object(dw_cierre, "_candados_borrados"), \
             patch.object(dw_cierre, "_exigir_frontera"), \
             patch.object(dw_cierre.fila_merge, "candado", return_value=contextlib.nullcontext()), \
             patch.object(dw_cierre.fila_merge, "traer_main", return_value=MAIN), \
             patch.object(dw_cierre.fila_merge, "fusion", return_value=FUSION), \
             patch.object(dw_cierre.fila_merge, "empujar",
                          side_effect=lambda project, f, main: empujes.append((f, main))), \
             patch.object(dw_cierre.fila_merge, "confirmar"), \
             con_gate as gate_mock, \
             patch.object(dw_cierre, "_registrar_total"), \
             patch.object(dw_cierre, "_carga_1m", return_value=0.0):
            try:
                resultado = dw_cierre._merge_pr("/tmp/app", 7, lambda: HEAD, ticket="T-SUITE")
            except ValueError as exc:
                return exc, gate_mock, empujes
        return resultado, gate_mock, empujes

    def test_mergear_corre_la_completa_una_vez_sobre_el_head_revisado(self):
        # Rojo sin el fix: `_merge_pr` no corría ninguna suite. La completa va en el chokepoint de
        # merge, con `etapa="mergear"` para auditar la fila. FILA-MERGE-ARBOL-EXACTO: se prueba la
        # fusión F del head revisado con main, y ese mismo F es el que se empuja.
        sha, gate_mock, empujes = self._merge()
        self.assertEqual(sha, FUSION)
        gate_mock.assert_called_once()
        args, kw = gate_mock.call_args
        self.assertEqual((args[1], kw.get("pr"), kw.get("gate_base"), kw.get("etapa")),
                         (FUSION, 7, MAIN, "mergear"))
        self.assertEqual(empujes, [(FUSION, MAIN)])

    def test_completa_en_rojo_no_mergea_y_devuelve_la_pr(self):
        # La ValueError del gate sube al llamador (la PR vuelve al PM) y el
        # push de F nunca se ejecuta.
        exc, gate_mock, empujes = self._merge(
            gate_efecto=ValueError("gate en rojo: no se mergeó"))
        self.assertIsInstance(exc, ValueError)
        self.assertIn("gate en rojo", str(exc))
        gate_mock.assert_called_once()
        self.assertEqual(empujes, [])


if __name__ == "__main__":
    unittest.main()
