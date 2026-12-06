#!/usr/bin/env python3
"""GATE-COLA-HUERFANA: the fondo pass harvests a running gate whose owner and drainer died.

Single regression pin for the hoist: with the drainer lock held by a stuck
predecessor, `drenar` (the fondo gate phase) still harvests the orphan
(`_terminar` + notice) with no new enqueue. Without the fix the orphan stays
`corriendo` (red); with the fix it lands `rojo` (green).
"""
import time
import unittest
from unittest import mock

import gate.queue as gate_cola  # noqa: E402
from core import rust_puente  # noqa: E402
from unit.gate.test_gate_cola import ColaBase  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

DEAD_OWNER = 99999999


@lento('gate bridge to the real binary: each op runs the real relay')
@integracion
class FondoHarvestTest(ColaBase):
    def _orphan(self, verdict):
        orphan = self.encolo("4" * 40, "entrega", root=self.gest,
                             quien="PM-x", ticket="T-9")
        started = time.time() - 60
        with gate_cola._bloqueo(self.gest):
            rows = gate_cola._leer(self.gest)
            rows[0].update(estado="corriendo", dueno=DEAD_OWNER,
                           drenador=DEAD_OWNER, inicio_ts=started)
            gate_cola._escribir(self.gest, rows)
        rust_puente.llamar("gate_cola", {"op": "cola.record_verdict",
                                         "gestion": self.gest,
                                         "id": orphan["id"],
                                         "estado": verdict[0],
                                         "detalle": verdict[1],
                                         "ts": started + 5})
        return orphan

    def test_fondo_harvests_orphan_with_verdict_while_drainer_busy(self):
        orphan = self._orphan(("rojo", "1 fallo"))
        with mock.patch("core.pid.pid_vivo", return_value=False), \
             mock.patch.object(gate_cola, "_avisar") as notify, \
             gate_cola._drenador(self.gest):
            self.assertEqual(gate_cola.drenar([self.gest]), [])
            self.assertEqual({p["id"]: p["estado"]
                              for p in gate_cola._leer(self.gest)},
                             {orphan["id"]: "rojo"})
        self.assertEqual([c.args[0] for c in notify.call_args_list],
                         [self.gest])


if __name__ == "__main__":
    unittest.main()
