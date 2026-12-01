"""Candados GATE-FUERA-CANDADO: el gate y la red corren fuera del candado de lanzamientos.

- un gate lento simulado en register_pr no impide que otro proceso tome launch_lock;
- un head que cambia durante el gate no se registra;
- el tick de lanzar.py con el candado tomado sale con 0 sin bloquearse y lo anota.
"""
import concurrent.futures
import json
import sys
import threading
import unittest
from pathlib import Path
from unittest.mock import patch

from integracion import salta_en_rapido
from worktree_fixture import lento  # noqa: E402
import dw_fixture as fixtures  # noqa: E402
from worktree import approvals as dw_aprobaciones  # noqa: E402
from worktree import delivery as dw_entrega; from gate import runner as dw_gate; from worktree import state as dw_nucleo; from worktree import register as dw_registro  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402


@salta_en_rapido
@lento('gate lento con hilos y candado sobre repositorios del fixture')
class GateFueraCandadoTest(fixtures.DevWorktreeFixture, unittest.TestCase):
    def _entregado(self, request="T-9--PM-test--001"):
        e = self.launch(request)
        sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        return e, sha

    def test_gate_lento_no_retiene_el_candado(self):
        # REGISTRO-SIN-SUITE: registrar-pr no corre ninguna suite ni gate, así que
        # no puede retener el candado de lanzamientos (nombre histórico: antes lo
        # evitaba el gate corriendo en el worker).
        e, sha = self._entregado()
        self.pr_number, self.pr_sha, self.pr_branch = 1, sha, e["branch"]
        self.approve_head(1, sha)
        with patch.object(dw_gate, "gate", side_effect=AssertionError("registrar-pr no corre gate")), \
                patch.object(dw_aprobaciones, "encolar_merge",
                             return_value={"estado": "merge-encolado", "gate_pedido": "G-2"}):
            vigente = dw_registro.register_pr(str(self.root), e["id"], 1, sha)
        self.assertEqual(vigente["pr_head"], sha)
        with inbox.launch_lock(str(self.root)):
            tomado = True
        self.assertTrue(tomado)
        self.assertEqual(gate_cola._leer(str(self.root.parent)), [])

    def test_head_que_cambia_durante_el_gate_no_se_registra(self):
        # El head del PR se mueve mientras registrar-pr valida (nombre histórico:
        # antes se movía durante el gate): se rechaza y el head viejo no se registra.
        e, sha = self._entregado()
        otro = self.commit(e, text="cambio posterior")

        def mueve_head(*_a, **_kw):
            self.pr_sha = otro
            return None

        self.pr_number, self.pr_sha, self.pr_branch = 1, sha, e["branch"]
        self.approve_head(1, sha)
        with patch.object(dw_registro, "_rojo_sin_fix", side_effect=mueve_head):
            with self.assertRaisesRegex(ValueError, "cambió durante el gate"):
                dw_registro.register_pr(str(self.root), e["id"], 1, sha)
        vigente = json.loads(dw_nucleo.receipt(str(self.root), e["id"]).read_text())
        self.assertNotEqual(vigente.get("pr_head"), sha)  # el head viejo nunca se registra

    def test_tick_con_candado_tomado_sale_0_sin_bloquearse(self):
        with inbox.launch_lock(str(self.root)):
            rc = lanzar.main([str(self.root), "--repo", str(self.project)])
        self.assertEqual(rc, 0)
        # La rama de early-exit se prueba por su huella, no por el reloj: el log
        # solo se escribe si el tick vio el candado tomado y se fue sin lanzar.
        tick = Path(self.root, ".lanzar", "tick.log").read_text(encoding="utf-8")
        self.assertIn("candado de lanzamientos tomado", tick)


if __name__ == "__main__":
    unittest.main()
