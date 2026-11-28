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

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "adapters/opencode"))
from integracion import salta_en_rapido
import test_dev_worktree as fixtures  # noqa: E402
from dw import aprobaciones as dw_aprobaciones  # noqa: E402
from dw import entrega as dw_entrega, gate as dw_gate, nucleo as dw_nucleo, registro as dw_registro  # noqa: E402
import gate_cola  # noqa: E402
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

        def gate_lento(project, head, base=None, **_kw):
            # ACELERAR-ESPERAS-RELOJ: espera el Event que el test libera tras
            # tomar el candado, no `time.sleep(5)`: el reloj del caso es el
            # handoff entre hilos, no 5 s reales.
            empezado.set()
            liberado.wait(10)
            return head

        # GATE-COLA: el gate corre en el worker, no en registrar-pr.
        # SUITE-AL-MERGEAR: el registro pasa por `_gate_registro` (selección);
        # el doble cae a `gate()` porque aquí el gate no es reescribible.
        self.pr_number, self.pr_sha, self.pr_branch = 1, sha, e["branch"]
        self.approve_head(1, sha)
        with patch.object(dw_gate, "gate", side_effect=gate_lento), \
                patch.object(dw_aprobaciones, "encolar_merge",
                             return_value={"estado": "merge-encolado", "gate_pedido": "G-2"}):
            # El gate verde encola el merge; se dobla para medir solo este gate.
            pedido = dw_registro.register_pr(str(self.root), e["id"], 1, sha)
            self.assertEqual(pedido["status"], "gate-encolado")
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                futuro = pool.submit(gate_cola.avanzar, str(self.root.parent))
                self.assertTrue(empezado.wait(10), "el gate simulado no arrancó")
                # El candado se toma MIENTRAS el gate sigue esperando el Event:
                # estado observable, sin cronómetro que suba con la carga.
                with inbox.launch_lock(str(self.root)):
                    gate_fuera = empezado.is_set() and not liberado.is_set()
                liberado.set()
                hechos = futuro.result(timeout=20)
        self.assertTrue(gate_fuera, "el candado quedó retenido por el gate")
        self.assertEqual(hechos, [(pedido["gate_pedido"], "ok")])

    def test_head_que_cambia_durante_el_gate_no_se_registra(self):
        e, sha = self._entregado()
        otro = self.commit(e, text="cambio posterior")


        def gate_que_mueve_head(project, head, base=None, **_kw):

            self.pr_sha = otro
            return head

        # GATE-COLA: la revalidación corre en el worker; el fallo queda en el
        # pedido, no levanta en registrar-pr. El doble cae a `gate()` desde
        # `_gate_registro` (selección del registro, sin gate reescribible).
        self.pr_number, self.pr_sha, self.pr_branch = 1, sha, e["branch"]
        self.approve_head(1, sha)
        with patch.object(dw_gate, "gate", side_effect=gate_que_mueve_head):
            pedido = dw_registro.register_pr(str(self.root), e["id"], 1, sha)
            self.assertEqual(pedido["status"], "gate-encolado")
            hechos = gate_cola.avanzar(str(self.root.parent))
        # HEAD-CAMBIO-REENCOLA: la fila original queda en error y la cola la
        # reemplaza sola por un registro sobre el head vigente (`otro`).
        self.assertEqual([e_ for _, e_ in hechos][0], "error")
        final = next(p for p in gate_cola._leer(str(self.root.parent)) if p.get("estado") == "error")
        self.assertIn("cambió durante el gate", final.get("detalle") or "")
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
