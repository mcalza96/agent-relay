"""ATRIBUCION-VIVA (R2) · el rojo se atribuye sobre la base del gate.

Casos nuevos: el detalle real de G-2446, bases del gate, sincronizaciones
solas (#807, #822, #826) y bases viejas (G-2236, G-2346, G-2405). Reusa los
dobles de `test_merge_rojo_de_base` sin tocar sus asserts preexistentes.
"""
import unittest
from unittest import mock

from scripts.tests.unit.gate.test_merge_rojo_de_base import (  # noqa: E402
    BASE, DETALLE_G2304, MAIN_ARREGLADO, ROOT, TEST_G2304, Base,
)
from worktree import approvals as aprobaciones; from gate import runner as dw_gate; from worktree import state as nucleo  # noqa: E402
from gate import runner  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

# Se guarda antes de que `Base.setUp` doble `dw_gate.atribuir_rojo` (mismo módulo).
ATRIBUIR_REAL = runner.atribuir_rojo

DETALLE_G2446 = DETALLE_G2304
TEST_G2446 = TEST_G2304
FUSION_G2446 = "7c8aa963e0f4968831d957fc633e98b986459aec"
BASE_G2446 = "7387772ad4504214d1b0b6c1da57fb645a3f3dff"
GATE_BASE_G2446 = "4e75867563d82e6072f9a0322e21eef986a8bdcc"
RUTA_G2446 = "scripts/tests/integration/gate/test_frontera.py"

# Datos reales de gate-cola.jsonl / gates.jsonl. En los casos sync-solo la
# `base` vieja se modela con la constante BASE del archivo reutilizado: esas
# filas no traen `base`, pero sí head, gate_base, fusión y detalle reales.
SYNC_807 = (
    807, "G-1982", "e4b1416c4961a1b4cef4dc6672c598303824a48b",
    "21c9145ad44fb6aabf26fab27002c7b53c4767c2",
    "d32a9811af3f343d1d5eb24d7a753db77417d945",
    "gate rechazado (1); se conserva el worktree; tests fallidos: "
    "test_gate_merge_rapido.AfinidadTest > "
    "test_los_consumidores_del_arbol_declaran_la_etiqueta (modulo='test_relay_entrada_unica')")
SYNC_822 = (
    822, "G-2009", "b97b182a0c6df4cb3f85680a1a127f828e4bc240",
    "22f0cba1590751bc601ae1802a1e92df8e7aca3c",
    "64316d7adc7ebcd641610b7822d7b0c5f78f2e30",
    "gate rechazado (1); se conserva el worktree; tests fallidos: "
    "test_linea_pedidos_vivos.LineaPedidosVivosTest > "
    "test_merge_no_cierra_linea_con_pedido_vivo_y_la_entrega_entra")
SYNC_826 = (
    826, "G-2033", "ae1afa53efaa13307203752cfaf3157028c41463",
    "0644eee224d45bd6ed35a6bad0fab54ecf3e69c5",
    "a68d31646f514ab67fe3f17b218884972e600541",
    "gate rechazado (1); se conserva el worktree; tests fallidos: "
    "unit.observe.test_dream_pmpo.CliTest > test_cli_pmpo_ok")

BASE_VIEJA_2236 = (
    894, "G-2236", "3551fe1d92352d0e3c4e38870e5604f971603397",
    "e527faedfe59c3026ff156cda4b4e435a8c35d7e",
    "fca0612b197312e26b15cb2308d4352ea2889138",
    "gate rechazado (1); se conserva el worktree; tests fallidos: "
    "test_main_una_fuente.Candado > "
    "test_el_arbol_real_no_tiene_grafias_fuera_de_la_primitiva")
BASE_VIEJA_2346 = (
    925, "G-2346", "f0b0a7ed6284b83da89f8c197c0126bc7b08bfce",
    "91fee2c0367ef7aaffac899b74e2378d9855a52f",
    "e3b8b137292392f8dfd69b9635bc9030ea592a4b",
    "gate rechazado (1); se conserva el worktree; tests fallidos: "
    "unit.worktree.test_motor_encender.MotorEncenderTest > "
    "test_agent_relay_tiene_el_motor_encendido")
BASE_VIEJA_2405 = (
    939, "G-2405", "6ec5ad714acde5a5f36a467eb9b2dd6f3bbbb1ef",
    "273bf3124deaa62038e87f47c8eb8cdd7e24f912",
    "c2f76f4bd78dd0b75458a541c1c9a6e0aeb2046e",
    "gate rechazado (1); se conserva el worktree; tests fallidos: "
    "unit.launcher.test_ejec_dp.OportunidadesTest > test_los_4_tipos_disparan")


class DobleGit(Base):
    """Agrega el `merge-base` que `Base` no necesitaba."""

    def setUp(self):
        super().setUp()
        self.git_llamadas = []
        self.base_merge = None
        parche = mock.patch.object(nucleo, "git", self._git)
        parche.start()
        self.addCleanup(parche.stop)

    def _git(self, project, *args):
        self.git_llamadas.append(args)
        if args and args[0] == "merge-base":
            return self.base_merge or self.main
        return self.main

    def atribuir_real(self, detalle, base):
        """Corre `atribuir_rojo` de verdad con la corrida acotada doblada."""
        tests = dw_gate.tests_del_detalle(detalle)
        comandos = []

        def correr(project, tip, comando, **kw):
            comandos.append(comando)
            return (1, "", ({"tests": 1, "fallidos": 1, "errores": 0,
                             "nombres": tests}, []))

        with mock.patch.object(runner, "_commit", return_value=base), \
             mock.patch.object(runner, "_correr_en_temporal", correr):
            veredicto, razon = ATRIBUIR_REAL(str(ROOT), base, tests)
        return veredicto, razon, comandos


class PuenteTest(unittest.TestCase):
    def test_dw_gate_expone_el_selector_publico(self):
        selectores = getattr(runner, "selectores", None)
        self.assertIsNotNone(selectores)
        self.assertIs(dw_gate, runner)
        self.assertIs(getattr(dw_gate, "selectores", None), selectores)
        self.assertIs(dw_gate.atribuir_rojo, runner.atribuir_rojo)
        self.assertIs(dw_gate.tests_del_detalle, runner.tests_del_detalle)

    def test_el_selector_publico_da_la_ruta_de_g2446(self):
        selectores = getattr(runner, "selectores", None)
        self.assertIsNotNone(selectores)
        tests = dw_gate.tests_del_detalle(DETALLE_G2446)
        self.assertEqual(selectores(str(ROOT), tests), [RUTA_G2446])


class SeleccionTest(DobleGit):
    def test_detalle_real_de_g2446_da_veredicto_y_no_codigo_1_sin_explicacion(self):
        veredicto, razon, comandos = self.atribuir_real(DETALLE_G2446, GATE_BASE_G2446)
        self.assertEqual(veredicto, "main-rojo")
        self.assertNotIn("falló (código 1)", razon)
        self.assertIn(RUTA_G2446, comandos[0])
        self.assertNotIn("scripts.tests.integration", comandos[0])


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class BaseDelGateTest(DobleGit):
    """La atribución corre sobre la base del gate, no sobre la base del pedido."""

    def pedido(self, **cambios):
        return super().pedido(base=BASE_G2446, fusion=FUSION_G2446,
                              detalle=DETALLE_G2446, **cambios)

    def test_main_no_avanzó_desde_la_base_del_gate_queda_en_espera(self):
        self.main = GATE_BASE_G2446
        self.base_merge = GATE_BASE_G2446
        self.sembrar(self.pedido())
        texto = aprobaciones.alarma_merge_rojo(
            self.root, self.pedido(), "rojo", DETALLE_G2446)
        self.assertIn("rojo de base, reencolado", texto)
        self.assertEqual(self.corridas[0][1], GATE_BASE_G2446)
        self.assertEqual(self.esperas, [("G-1", GATE_BASE_G2446, [TEST_G2446])])
        self.assertEqual(self.fila()["estado"], "espera")

    def test_main_avanzó_desde_la_base_del_gate_reencola_una_vez(self):
        self.main = MAIN_ARREGLADO
        self.base_merge = GATE_BASE_G2446
        pedido = self.pedido()
        self.sembrar(pedido)
        aprobaciones.alarma_merge_rojo(self.root, pedido, "rojo", DETALLE_G2446)
        aprobaciones.alarma_merge_rojo(self.root, pedido, "rojo", DETALLE_G2446)
        self.assertEqual(self.corridas[0][1], GATE_BASE_G2446)
        fila = self.fila()
        self.assertEqual(fila["estado"], "encolado")
        self.assertEqual(fila["reencolado_main_sha"], MAIN_ARREGLADO)


class NoConcluyenteTest(DobleGit):
    def test_la_alarma_dice_la_razón_no_solo_la_etiqueta(self):
        self.veredicto = ("no-concluyente", "")
        self.sembrar(self.pedido())
        texto = aprobaciones.alarma_merge_rojo(
            self.root, self.pedido(), "rojo", DETALLE_G2446)
        self.assertIn("atribución: no concluyente", texto)
        self.assertIn("sin razón declarada", texto)
        self.assertNotIn("no concluyente ()", texto)


class SyncSoloTest(DobleGit):
    """Solo commits `Sincroniza … con main`: rojo de base, nunca de la PR."""

    def verificar(self, caso):
        pr, gate_id, head, gate_base, fusion, detalle = caso
        self.main = MAIN_ARREGLADO
        veredicto, razon, comandos = self.atribuir_real(detalle, gate_base)
        self.assertEqual(veredicto, "main-rojo")
        self.assertNotIn("falló (código 1)", razon)
        self.assertNotIn("scripts.tests.", comandos[0])
        self.veredicto = (veredicto, razon)
        pedido = self.pedido(pr=pr, id=gate_id, ticket=gate_id, head=head, base=BASE,
                             gate_base=gate_base, fusion=fusion, detalle=detalle)
        self.sembrar(pedido)
        texto = aprobaciones.alarma_merge_rojo(self.root, pedido, "rojo", detalle)
        self.assertIn("rojo de base, reencolado", texto)
        self.assertNotIn("falla solo con tu PR", texto)
        self.assertNotIn("atribución: no concluyente", texto)
        self.assertEqual(self.corridas[0][1], gate_base)
        self.assertEqual([clase for clase, _, _ in self.avisos], ["estado"])
        fila = self.fila()
        self.assertEqual(fila["estado"], "encolado")
        self.assertEqual(fila["reencolado_main_sha"], MAIN_ARREGLADO)
        self.assertEqual(fila["ticket"], gate_id)

    def test_sync_solo_807(self):
        self.verificar(SYNC_807)

    def test_sync_solo_822(self):
        self.verificar(SYNC_822)

    def test_sync_solo_826(self):
        self.verificar(SYNC_826)


class BaseViejaTest(DobleGit):
    """Base registrada distinta del main del inicio: se recalcula el merge-base."""

    def verificar(self, caso):
        pr, gate_id, head, base, fusion, detalle = caso
        self.main = MAIN_ARREGLADO
        self.base_merge = base
        veredicto, razon, comandos = self.atribuir_real(detalle, base)
        self.assertEqual(veredicto, "main-rojo")
        self.assertNotIn("falló (código 1)", razon)
        self.assertNotIn("scripts.tests.", comandos[0])
        self.veredicto = (veredicto, razon)
        pedido = self.pedido(pr=pr, id=gate_id, ticket=gate_id, head=head, base=base,
                             fusion=fusion, detalle=detalle)
        self.sembrar(pedido)
        texto = aprobaciones.alarma_merge_rojo(self.root, pedido, "rojo", detalle)
        self.assertIn("rojo de base, reencolado", texto)
        self.assertNotIn("falla solo con tu PR", texto)
        self.assertIn(("merge-base", base, fusion), self.git_llamadas)
        self.assertEqual(self.corridas[0][1], base)
        self.assertEqual([clase for clase, _, _ in self.avisos], ["estado"])
        fila = self.fila()
        self.assertEqual(fila["estado"], "encolado")
        self.assertEqual(fila["ticket"], gate_id)

    def test_base_vieja_g2236(self):
        self.verificar(BASE_VIEJA_2236)

    def test_base_vieja_g2346(self):
        self.verificar(BASE_VIEJA_2346)

    def test_base_vieja_g2405(self):
        self.verificar(BASE_VIEJA_2405)


if __name__ == "__main__":
    unittest.main()
