"""COLA-REUBICA-REVISION: una revisión `ok` vale para el commit entregado si
ambos dan el mismo árbol al fusionarse con main. Un `devuelve` sigue atado al
commit exacto. Criterios 1 a 4 con doble de `fila_merge.misma_fusion` (sin
subprocess ni git); reutiliza la fixture de `test_motor_revisar`.
"""
import sys
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from dw import fila_merge, revision  # noqa: E402
from test_motor_revisar import MotorRevisarTest, PEDIDO, PR, SHA, SHA_NUEVO, PM  # noqa: E402


class ColaReubicaRevisionTest(MotorRevisarTest):
    """La fixture de MOTOR-REVISAR: proyecto, recibo, log, firmas y tablero."""

    def _con_revision(self, veredicto, commit_revision, commit_recibo=SHA_NUEVO):
        datos = self._datos()
        datos["commit"] = commit_recibo
        datos["revision"] = {"veredicto": veredicto, "commit": commit_revision,
                             "por": PM, "motivo": "", "fecha": "2026-11-29T00:00:00+00:00"}
        self._recibo(datos)

    def _faltantes(self):
        return revision.faltantes(str(self.root), PR)

    def test_criterio1_misma_fusion_no_falta(self):
        self._con_revision("ok", SHA)
        with mock.patch.object(fila_merge, "misma_fusion", return_value=True) as doble:
            self.assertEqual(self._faltantes(), [])
        doble.assert_called_once_with(str(self.project), SHA, SHA_NUEVO)

    def test_criterio2_arbol_distinto_si_falta(self):
        self._con_revision("ok", SHA)
        with mock.patch.object(fila_merge, "misma_fusion", return_value=False) as doble:
            self.assertEqual(self._faltantes(), [PEDIDO])
        doble.assert_called_once_with(str(self.project), SHA, SHA_NUEVO)

    def test_criterio3_devuelve_nunca_hereda(self):
        self._con_revision("devuelve", SHA)
        with mock.patch.object(fila_merge, "misma_fusion", return_value=True) as doble:
            self.assertEqual(self._faltantes(), [PEDIDO])
        doble.assert_not_called()

    def test_criterio4_vigente_no_llama_a_misma_fusion(self):
        self._con_revision("ok", SHA, commit_recibo=SHA)
        with mock.patch.object(fila_merge, "misma_fusion",
                               side_effect=AssertionError("no debía llamarse")) as doble:
            self.assertEqual(self._faltantes(), [])
        doble.assert_not_called()


if __name__ == "__main__":
    import unittest
    unittest.main()
