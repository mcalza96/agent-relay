"""GATE-ADMISION-CARGA: under load the queue claims one gate at a time, no extra lane."""
import os
import unittest
from unittest import mock

import core.config as _g
import gate.queue as gate_cola


class AdmisionCargaTest(unittest.TestCase):
    def _alta(self, carga, cpus=10):
        with mock.patch.object(_g, "en_suite", return_value=False), \
             mock.patch.object(os, "getloadavg", return_value=(carga, 0, 0)), \
             mock.patch.object(os, "cpu_count", return_value=cpus):
            return gate_cola._carga_alta()

    def test_load_above_cpus_is_high(self):
        self.assertTrue(self._alta(21.0))
        self.assertFalse(self._alta(9.5))

    def test_off_inside_the_test_suite(self):
        with mock.patch.object(os, "getloadavg", return_value=(99.0, 0, 0)):
            self.assertFalse(gate_cola._carga_alta())  # core.config.en_suite() is True here

    def test_claim_under_load_asks_for_one_gate_and_no_lane(self):
        vistos, cola = [], [dict(id="G-1", tipo="merge", seq=1), dict(id="G-2", tipo="entrega", seq=2)]
        def reclamo(pedidos, conc, carril, clave):
            vistos.append((conc, carril, [p["id"] for p in sorted(cola, key=clave)]))
            return None
        for alta in (True, False):
            with mock.patch.object(gate_cola, "_carga_alta", return_value=alta), \
                 mock.patch.object(gate_cola.frontera, "reclamo_carril", side_effect=reclamo), \
                 mock.patch.object(gate_cola.frontera, "cupo_carril", return_value=1), \
                 mock.patch.object(gate_cola, "_concurrencia", return_value=4), \
                 mock.patch.object(gate_cola, "_leer", return_value=[]), \
                 mock.patch.object(gate_cola, "_bloqueo", mock.MagicMock()):
                self.assertIsNone(gate_cola._reclamar("/x/gestion"))
        self.assertEqual(vistos, [(1, 0, ["G-2", "G-1"]), (4, 1, ["G-1", "G-2"])])  # loaded: entrega first


if __name__ == "__main__":
    unittest.main()
