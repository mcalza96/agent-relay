"""MOTOR-REGISTRA-REUBICADA: la PR reubicada hereda el --sin-rojo y avisa una vez por head.

Los dobles de `git` y `gh` son los de `registro_fixture`: sin subprocess ni git
directo en los tests (T1). El criterio 1 (re-registro por el motor) vive en Rust:
`relay-engine/tests/motor_reglas.rs::reubicada_con_head_nuevo_se_re_registra_y_reubicando_no`.
"""
from __future__ import annotations

import sys
import unittest
from pathlib import Path
from unittest.mock import patch

from gate import merge_row as fila_merge  # noqa: E402
from gate import red as rojo  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
X = "f" * 40          # head viejo, registrado en el recibo
Y = "d" * 40          # head local tras la reubicación (HEAD del doble de git)
MAIN = "c" * 40
MOTIVO = "OK del dueño M-5098: movimiento puro ESTRUCTURA"


class HerenciaTest(unittest.TestCase):
    """Criterio 2: `sin_rojo_vigente` es el único lector del heredado."""

    def _datos(self, **campos):
        datos = {"sin_rojo": MOTIVO, "pr_head": X}
        datos.update(campos)
        return datos

    def test_hereda_el_motivo_validado(self):
        with patch.object(fila_merge, "misma_fusion", return_value=True) as como:
            self.assertEqual(rojo.sin_rojo_vigente("proyecto", self._datos(), MAIN, Y), MOTIVO)
        como.assert_called_once_with("proyecto", X, Y, MAIN)

    def test_motivo_sin_cita_no_hereda(self):
        datos = self._datos(sin_rojo="OK del dueño: movimiento puro")
        with patch.object(fila_merge, "misma_fusion", return_value=True):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", datos, MAIN, Y))

    def test_solo_tests_no_hereda(self):
        datos = self._datos(sin_rojo=rojo._puerta().SOLO_TESTS)
        with patch.object(fila_merge, "misma_fusion", return_value=True):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", datos, MAIN, Y))

    def test_ultimo_registro_no_fue_la_excepcion_no_hereda(self):
        datos = self._datos(rojo={"base": MAIN, "head": X})
        with patch.object(fila_merge, "misma_fusion", return_value=True):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", datos, MAIN, Y))

    def test_conflicto_o_arbol_distinto_no_hereda(self):
        with patch.object(fila_merge, "misma_fusion", return_value=False):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", self._datos(), MAIN, Y))

    def test_git_que_falla_no_hereda(self):
        with patch.object(fila_merge, "misma_fusion", side_effect=ValueError("git roto")):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", self._datos(), MAIN, Y))

    def test_sin_head_de_pr_no_hereda(self):
        datos = self._datos(pr_head=None)
        with patch.object(fila_merge, "misma_fusion", return_value=True):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", datos, MAIN, Y))


if __name__ == "__main__":
    unittest.main()
