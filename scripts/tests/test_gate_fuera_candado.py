"""Candados GATE-FUERA-CANDADO: el gate y la red corren fuera del candado de lanzamientos.

- un gate lento simulado en register_pr no impide que otro proceso tome launch_lock;
- un head que cambia durante el gate no se registra;
- el tick de lanzar.py con el candado tomado sale con 0 sin bloquearse y lo anota.
"""
import concurrent.futures
import json
import sys
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "adapters/opencode"))
from integracion import salta_en_rapido
import test_dev_worktree as fixtures  # noqa: E402
from dw import entrega as dw_entrega, gate as dw_gate, nucleo as dw_nucleo  # noqa: E402
import inbox  # noqa: E402
import lanzar  # noqa: E402


@salta_en_rapido
class GateFueraCandadoTest(fixtures.DevWorktreeFixture, unittest.TestCase):
    def _entregado(self, request="T-9--PM-test--001"):
        e = self.launch(request)
        sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        return e, sha

    def test_gate_lento_no_retiene_el_candado(self):
        e, sha = self._entregado()
        empezado = threading.Event()
        liberado = threading.Event()

        def gate_lento(project, tip, ticket=None, pr=None, *, clase="mejora", **_kw):
            # ACELERAR-ESPERAS-RELOJ: espera el Event que el test libera tras
            # tomar el candado, no `time.sleep(5)`: el reloj del caso es el
            # handoff entre hilos, no 5 s reales.
            empezado.set()
            liberado.wait(10)
            return tip

        with patch.object(dw_gate, "gate", side_effect=gate_lento):
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                futuro = pool.submit(self.register_pr, e, sha)
                self.assertTrue(empezado.wait(10), "el gate simulado no arrancó")
                t0 = time.monotonic()
                with inbox.launch_lock(str(self.root)):
                    retenido = time.monotonic() - t0
                liberado.set()
                futuro.result(timeout=20)
        self.assertLess(retenido, 4, f"el candado quedó retenido por el gate ({retenido:.1f} s)")

    def test_head_que_cambia_durante_el_gate_no_se_registra(self):
        e, sha = self._entregado()
        otro = self.commit(e, text="cambio posterior")


        def gate_que_mueve_head(project, tip, ticket=None, pr=None, *, clase="mejora", **_kw):

            self.pr_sha = otro
            return tip

        with patch.object(dw_gate, "gate", side_effect=gate_que_mueve_head):
            with self.assertRaisesRegex(ValueError, "cambió durante el gate"):
                self.register_pr(e, sha)
        vigente = json.loads(dw_nucleo.receipt(str(self.root), e["id"]).read_text())
        self.assertNotIn("pr", vigente)

    def test_tick_con_candado_tomado_sale_0_sin_bloquearse(self):
        with inbox.launch_lock(str(self.root)):
            t0 = time.monotonic()
            rc = lanzar.main([str(self.root), "--repo", str(self.project)])
            demorado = time.monotonic() - t0
        self.assertEqual(rc, 0)
        self.assertLess(demorado, 5, f"el tick se encoló detrás del candado ({demorado:.1f} s)")
        tick = Path(self.root, ".lanzar", "tick.log").read_text(encoding="utf-8")
        self.assertIn("candado de lanzamientos tomado", tick)


if __name__ == "__main__":
    unittest.main()
