"""RETRY-PR-ABIERTA-REGISTRA: a delivered receipt with a trace of its own PR
registers even when it still carries the lote line and its waiting state.

No sleep and no subprocess: receipts are plain dicts and the waiting path is
observed with a mock, so every case is deterministic.
"""
from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import worktree.engine as motor
from worktree import state as nucleo
from worktree import engine_register

PID_928 = "ESTRUCTURA-CORTE-CAPAS-ENTRADAS--PM-ejecutable--20261201012422-94009"
RAMA_928 = "dev/ESTRUCTURA-CORTE-CAPAS-ENTRADAS--PM-ejecutable--20261201003629-717"
LOTE = "lote-ejecutable"


class RetryOpenPrRegistersTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="retry-open-pr-")
        self.addCleanup(temporal.cleanup)
        self.root = str(Path(temporal.name) / "inbox")
        (Path(self.root) / nucleo.QUEUE_DIRNAME).mkdir(parents=True)
        self.addCleanup(patch.stopall)

    def _receipt(self, pid, rama, **campos):
        datos = {
            "id": pid,
            "status": "delivered",
            "branch": rama,
            "commit": "0db8aaeafbb35484064d392c0bbc91b5b4973727",
            "pr": None,
            "linea": LOTE,
            "espera": {"regla": "registrar", "tipo": "lote", "de": LOTE, "intentos": 4},
        }
        datos.update(campos)
        return datos

    def _entry(self, **campos):
        entrada = {"linea": LOTE, "project": "/app", "ticket": "T-928"}
        entrada.update(campos)
        return entrada

    def _recibo_en_cola(self, datos):
        ruta = nucleo.receipt(self.root, datos["id"])
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(json.dumps(datos), encoding="utf-8")

    def test_historical_928_receipt_registers_despite_lote_wait(self):
        # The retry lives on the PR's branch, not on dev/<id>, and its receipt
        # has no pr_retry/rama_pr: only the branch reveals its own PR.
        datos = self._receipt(PID_928, RAMA_928)
        self._recibo_en_cola(datos)
        self.assertTrue(engine_register.aplica(self.root, self._entry(), datos))

    def test_plain_lote_order_without_own_pr_keeps_waiting(self):
        pid = "T-1--PM-ejecutable--002"
        datos = self._receipt(pid, f"dev/{pid}", commit="b" * 40)
        self._recibo_en_cola(datos)
        pendiente = {"id": "T-2--PM-ejecutable--003", "linea": LOTE,
                     "status": "delivered", "linea_integrada": None}
        self._recibo_en_cola(pendiente)
        with patch.object(motor, "_espera") as espera:
            self.assertFalse(engine_register.aplica(self.root, self._entry(), datos))
        espera.assert_called_once()

    def test_not_delivered_does_not_apply(self):
        datos = self._receipt(PID_928, RAMA_928)
        datos["status"] = "superseded"
        self.assertFalse(engine_register.aplica(self.root, self._entry(), datos))

    def test_pr_without_relocation_does_not_apply(self):
        datos = self._receipt(PID_928, RAMA_928, pr=928)
        self.assertFalse(engine_register.aplica(self.root, self._entry(), datos))


if __name__ == "__main__":
    unittest.main()
