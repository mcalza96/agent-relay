"""Candados ENTREGA-SUITE: `entregar` corre el gate sobre el commit antes del recibo.

- gate rojo nuevo (no hereda de base): no hay recibo y el error sube con los fallos;
- gate rojo heredado (todo el rojo falla igual en la base): hay recibo con `rojo_base`;
- gate verde: hay recibo;
- el gate corre fuera de launch_lock (GATE-FUERA-CANDADO);
- reentrega idempotente: devuelve el recibo sin correr el gate.
"""
import fcntl
import sys
import unittest
from pathlib import Path

from integracion import salta_en_rapido
import dw_fixture as fixtures  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree import delivery as dw_entrega; from worktree import state as dw_nucleo  # noqa: E402


@salta_en_rapido
@lento('gate real en subproceso con junit sobre repositorio del fixture')
class EntregaSuiteTest(fixtures.DevWorktreeFixture, unittest.TestCase):
    def _entrega(self):
        e = self.launch("T-9--PM-test--001")
        return e, self.commit(e)

    def _deliver(self, e, sha):
        return dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])

    def test_gate_rojo_nuevo_no_deja_recibo_y_sube_los_fallos(self):
        e, sha = self._entrega()
        self.entrega_gate.side_effect = ValueError("gate en rojo: test_x")
        dw_entrega._gate.rojos_heredados.return_value = None
        with self.assertRaisesRegex(ValueError, "test_x"):
            self._deliver(e, sha)
        self.assertFalse(dw_nucleo.receipt(str(self.root), e["id"]).exists())

    def test_gate_rojo_heredado_deja_recibo_con_rojo_base(self):
        e, sha = self._entrega()
        self.entrega_gate.side_effect = ValueError("gate en rojo: test_x")
        dw_entrega._gate.rojos_heredados.return_value = ["test_x"]
        data = self._deliver(e, sha)
        self.assertTrue(dw_nucleo.receipt(str(self.root), e["id"]).exists())
        self.assertEqual(data["rojo_base"], {"tests": ["test_x"], "base": e["base"]})

    def test_gate_verde_deja_recibo_y_corre_fuera_del_candado(self):
        e, sha = self._entrega()

        def gate_verde(project, tip, ticket=None, pr=None, *, etapa=None, **_kw):
            with open(self.root / ".lanzar" / ".lanzar.lock", "a+") as f:  # sondeo sin bloquear
                try:
                    fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    self.fail("el gate corrió con launch_lock tomado")
            self.assertEqual(etapa, "entrega")
            return tip

        self.entrega_gate.side_effect = gate_verde
        data = self._deliver(e, sha)
        self.assertEqual(data["commit"], sha)
        self.assertTrue(dw_nucleo.receipt(str(self.root), e["id"]).exists())
        self.assertEqual(self.entrega_gate.call_count, 1)

    def test_reentrega_del_mismo_commit_no_corre_el_gate(self):
        e, sha = self._entrega()
        primero = self._deliver(e, sha)
        self.entrega_gate.side_effect = AssertionError("no debe correr")
        self.assertEqual(self._deliver(e, sha), primero)
        self.assertEqual(self.entrega_gate.call_count, 1)


if __name__ == "__main__":
    unittest.main()
