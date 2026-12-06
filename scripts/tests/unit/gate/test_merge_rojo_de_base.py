"""MERGE-ROJO-DE-BASE · un rojo de base se reencola solo cuando main avanza.

Cinco casos, sin suite ni subprocesos: el runner de atribución, el book de
hechos y la cola se doblan en los chokepoints reales. Nunca se mergea.
"""
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parents[2]
ROOT = SCRIPTS.parent

import gate.queue as gate_cola  # noqa: E402
import core.config as gestion  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from worktree import approvals as aprobaciones; from gate import runner as dw_gate; from worktree import state as nucleo  # noqa: E402
from gate import runner  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

BASE = "a" * 40
MAIN_ARREGLADO = "b" * 40
HEAD = "f" * 40
PR = 910
DETALLE_G2304 = (
    "gate rechazado (1); se conserva el worktree; tests fallidos: "
    "integration.gate.test_frontera.FronteraTest > "
    "test_deuda_y_violaciones_coinciden_en_el_arbol_real")
TEST_G2304 = ("integration.gate.test_frontera.FronteraTest."
              "test_deuda_y_violaciones_coinciden_en_el_arbol_real")
SELECTOR_G2304 = "scripts.tests." + TEST_G2304

# `dw.gate` y `gate.runner` son el MISMO módulo: se guarda antes de los dobles.
PONER_EN_ESPERA = gate_cola.poner_en_espera


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = str(Path(self.tmp.name) / "inbox")
        self.gest = str(Path(self.tmp.name) / "gestion")
        Path(self.root, ".sesiones").mkdir(parents=True)
        self.avisos, self.esperas = [], []
        self.main = BASE
        self.veredicto = ("main-rojo", TEST_G2304)
        dobles = (
            (ruteo, "enviar", self._enviar),
            (ruteo, "_leer_hechos", lambda root: []),
            (ruteo, "_escribir_hechos", lambda root, cambio: None),
            (gate_cola, "linea_estado", lambda root, pedido: "gate rojo"),
            (gate_cola, "poner_en_espera", self._poner),
            (gate_cola, "_despertar", lambda gest: None),
            (gestion, "raiz_gestion", lambda project: self.gest),
            (nucleo, "git", lambda project, *args: self.main),
            (dw_gate, "atribuir_rojo", self._atribuir),
        )
        for objetivo, nombre, doble in dobles:
            parche = mock.patch.object(objetivo, nombre, doble)
            parche.start()
            self.addCleanup(parche.stop)
        self.corridas = []

    def _enviar(self, root, clase, remitente, texto, **kw):
        self.avisos.append((clase, texto, kw))
        return "M-1"

    def _poner(self, gest, pid, sha, tests):
        self.esperas.append((pid, sha, tests))
        return PONER_EN_ESPERA(gest, pid, sha, tests)

    def _atribuir(self, project, base, tests):
        self.corridas.append((project, base, list(tests)))
        return self.veredicto

    def pedido(self, **cambios):
        return {"project": str(ROOT), "pr": PR, "head": HEAD, "id": "G-1",
                "ticket": "GATE-CARRIL-ENTREGA", "quien": "PM-ejecutable",
                "base": BASE, "detalle": DETALLE_G2304, **cambios}

    def sembrar(self, pedido):
        def cambio(filas):
            filas.append({**pedido, "estado": "rojo"})
            return [pedido["id"]]
        gate_cola.actualizar(self.gest, cambio)

    def fila(self):
        return gate_cola._leer(self.gest)[0]


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class BaseRotoTest(Base):
    def test_base_roja_con_main_roto_queda_en_espera_y_lo_dice(self):
        self.sembrar(self.pedido())
        texto = aprobaciones.alarma_merge_rojo(
            self.root, self.pedido(), "rojo", DETALLE_G2304)
        self.assertIn("rojo de base, reencolado", texto)
        self.assertEqual(self.esperas, [("G-1", BASE, [TEST_G2304])])
        self.assertEqual(self.fila()["estado"], "espera")
        self.assertEqual(self.corridas[0][1], BASE)


class BaseArregladaTest(Base):
    def test_base_roja_con_main_arreglado_reencola_sin_espera(self):
        self.main = MAIN_ARREGLADO
        self.sembrar(self.pedido())
        texto = aprobaciones.alarma_merge_rojo(
            self.root, self.pedido(), "rojo", DETALLE_G2304)
        self.assertIn("rojo de base, reencolado", texto)
        self.assertEqual(self.esperas, [])
        fila = self.fila()
        self.assertEqual(fila["estado"], "encolado")
        self.assertEqual(fila["reencolado_main_sha"], MAIN_ARREGLADO)

    def test_mismo_pr_head_main_no_se_reencola_dos_veces(self):
        self.main = MAIN_ARREGLADO
        pedido = self.pedido()
        self.sembrar(pedido)
        aprobaciones.alarma_merge_rojo(self.root, pedido, "rojo", DETALLE_G2304)
        aprobaciones.alarma_merge_rojo(self.root, pedido, "rojo", DETALLE_G2304)
        filas = gate_cola._leer(self.gest)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["estado"], "encolado")
        self.assertEqual(filas[0]["reencolado_main_sha"], MAIN_ARREGLADO)


class PrRojoTest(Base):
    def test_test_verde_en_la_base_es_pr_rojo_y_no_reencola(self):
        self.veredicto = ("pr-rojo", "")
        self.main = MAIN_ARREGLADO
        self.sembrar(self.pedido())
        texto = aprobaciones.alarma_merge_rojo(
            self.root, self.pedido(), "rojo", DETALLE_G2304)
        self.assertEqual(self.corridas[0][1], BASE)
        self.assertIn("falla solo con tu PR", texto)
        self.assertEqual(self.esperas, [])
        self.assertEqual(self.fila()["estado"], "rojo")


class SeleccionTest(unittest.TestCase):
    def test_detalle_real_de_g2304_da_un_selector_que_la_plantilla_puede_correr(self):
        resumen = {"tests": 1, "nombres": [TEST_G2304], "fallidos": [TEST_G2304]}
        with mock.patch.object(runner, "_commit", return_value="base"), \
             mock.patch.object(runner, "_correr_en_temporal",
                               return_value=(1, "", (resumen, []))) as corrida:
            veredicto, _razon = runner.atribuir_rojo(
                str(ROOT), BASE, dw_gate.tests_del_detalle(DETALLE_G2304))
        comando = corrida.call_args.args[2]
        self.assertIn("scripts/tests/integration/gate/test_frontera.py", comando)
        self.assertEqual(veredicto, "main-rojo")


if __name__ == "__main__":
    unittest.main()
