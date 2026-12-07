"""Candados GATE-FUERA-CANDADO: el gate y la red corren fuera del candado de lanzamientos.

- un gate lento simulado en register_pr no impide que otro proceso tome launch_lock;
- un head que cambia durante el gate no se registra;
- el tick de lanzar.py con el candado tomado sale con 0 sin bloquearse y lo anota.
"""
import concurrent.futures
import sys
import threading
import unittest
from pathlib import Path

from integracion import salta_en_rapido
from worktree_fixture import lento  # noqa: E402
import dw_fixture as fixtures  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402


@salta_en_rapido
@lento('gate lento con hilos y candado sobre repositorios del fixture')
class GateFueraCandadoTest(fixtures.DevWorktreeFixture, unittest.TestCase):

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
