"""BATCH-UNINTEGRATED-READY: lote orders without an integrated commit still
drive the 45-minute clock, and an order with its own PR leaves the lote.

No sleep and no subprocess: the clock is a plain number passed as `ahora` and
the line reader is replaced with a double.
"""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import state as nucleo
from worktree import batch

AHORA = 1_000_000.0
LOTE = "lote-ejecutable"


class BatchUnintegratedReadyTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="batch-unintegrated-")
        self.addCleanup(temporal.cleanup)
        self.root = str(Path(temporal.name) / "inbox")
        (Path(self.root) / nucleo.QUEUE_DIRNAME).mkdir(parents=True)
        self.addCleanup(patch.stopall)

    def _pedidos(self, minutos):
        return [{"id": f"T-{i}--PM-ejecutable--00{i}", "linea": LOTE,
                 "status": "delivered", "linea_integrada": None,
                 "lote_ts": AHORA - minutos * 60,
                 "lote": {"lineas": 10}} for i in (1, 2)]

    def _exigir(self, pedidos):
        with patch("worktree.lines.line_requests", return_value=pedidos), \
             patch("worktree.lines.line", return_value={}):
            batch.exigir_listo(self.root, {"project": "/app"}, LOTE, ahora=AHORA)

    def test_unintegrated_orders_after_50_minutes_are_ready(self):
        pedidos = self._pedidos(50)
        self.assertTrue(batch.listo_para_pr(pedidos, ahora=AHORA, topes=batch.POR_DEFECTO))
        # Sin el fix, `exigir_listo` levanta `Espera`: unittest lo cuenta como
        # ERROR de carga y el rojo-sin-fix lo rechaza (M-2347). Convertirlo en
        # aserción conserva lo que prueba —el lote de 50 min debe estar listo—
        # y hace que la base falle por `assert`, no por excepción sin capturar.
        try:
            self._exigir(pedidos)
        except nucleo.Espera as espera:
            self.fail(f"el lote con 50 min ya debía estar listo: {espera}")

    def test_unintegrated_orders_after_10_minutes_still_wait(self):
        with self.assertRaises(nucleo.Espera):
            self._exigir(self._pedidos(10))

    def test_open_pedido_pr_is_own_pr_and_leaves_lote(self):
        pedido = {"id": "T-3--PM-ejecutable--003", "linea": LOTE,
                  "branch": "dev/T-3--PM-ejecutable--003", "pr": 938,
                  "status": "delivered"}
        self.assertEqual(batch.pr_propia(pedido), "PR #938")
        decision = batch.decidir(pedido, lineas=5, topes=batch.POR_DEFECTO)
        self.assertEqual(decision["destino"], "propio")
        self.assertIn("938", decision["motivo"])


if __name__ == "__main__":
    unittest.main()
