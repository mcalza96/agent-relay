"""CHECK-DESPIERTA-ENCOLADOS: `check` asegura el drenador si hay filas encoladas.

Un `encolar` desde código de dev se niega a lanzar el drenador y su evento se
pierde; sin este reconciliador, la cola quedaba quieta hasta otro evento
(G-2037/G-2038, 2026-11-30: 30 min encolados con 0 gates corriendo).
Autocontenido (TEST-DESPIERTA-AUTOCONTENIDO): no importa fixtures de otro
archivo de test, que ESTRUCTURA-TESTS-* mueve de carpeta.
"""
import datetime
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import gate.queue as gate_cola  # noqa: E402


class CheckDespiertaEncoladosTest(unittest.TestCase):
    def _check(self, pedidos):
        despiertos = []
        hoy = datetime.datetime.now().astimezone()
        with mock.patch.object(gate_cola, "reclamar_huerfanos", return_value=[]), \
             mock.patch.object(gate_cola, "_leer", return_value=pedidos), \
             mock.patch.object(gate_cola, "_despertar", despiertos.append):
            try:
                gate_cola.seccion_check("/root", "/gestion", hoy)
            except Exception:  # lo que siga en check no importa aquí
                pass
        return despiertos

    def test_fila_encolada_despierta_al_drenador(self):
        self.assertEqual(self._check([{"id": "G-1", "estado": "encolado"}]), ["/gestion"])

    def test_sin_encolados_no_despierta(self):
        self.assertEqual(self._check([{"id": "G-1", "estado": "ok"}]), [])


if __name__ == "__main__":
    unittest.main()
