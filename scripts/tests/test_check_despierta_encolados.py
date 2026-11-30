"""CHECK-DESPIERTA-ENCOLADOS: `check` asegura el drenador si hay filas encoladas.

Un `encolar` desde código de dev se niega a lanzar el drenador y su evento se
pierde; sin este reconciliador, la cola quedaba quieta hasta otro evento
(G-2037/G-2038, 2026-11-30: 30 min encolados con 0 gates corriendo).
"""
import datetime
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import estado_avisos  # noqa: E402
import gate_cola  # noqa: E402
import inbox  # noqa: E402
from tests.test_gate_cola import ColaBase  # noqa: E402


class CheckDespiertaEncoladosTest(ColaBase):
    def _check(self):
        hoy = datetime.datetime.now().astimezone()
        despiertos = []
        with mock.patch.object(gate_cola, "_despertar", despiertos.append), \
             mock.patch.object(inbox.umbrales, "leer", return_value={"gate_tope_s": 3600}), \
             mock.patch.object(estado_avisos, "anotar", return_value=None), \
             mock.patch.object(inbox, "send", return_value="M-1"):
            gate_cola.seccion_check("/root", self.gest, hoy)
        return despiertos

    def test_fila_encolada_despierta_al_drenador(self):
        self.encolo("7" * 40, "entrega", quien="PM-x")
        self.assertEqual(self._check(), [self.gest])

    def test_cola_vacia_no_despierta(self):
        self.assertEqual(self._check(), [])


if __name__ == "__main__":
    unittest.main()
