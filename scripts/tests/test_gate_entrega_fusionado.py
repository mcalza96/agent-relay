"""GATE-ENTREGA-FUSIONADO · la entrega gatea F = fusión(destino, head), no el head.

Candados con dobles de `fila_merge.fusion` y del gate: sin git real nuevo y sin
suite real. F es la misma primitiva que usa el merge; el verde queda por el
árbol de F, así el merge lo reutiliza si main no se movió. Conflicto de texto
se informa como conflicto, nunca como rojo de tests. main avanzado = suite
completa en el merge (fail-closed).
"""
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import gate_cola  # noqa: E402
import gestion  # noqa: E402
from dw import entrega as dw_entrega  # noqa: E402
from dw import fila_merge  # noqa: E402
from dw import gate as dw_gate  # noqa: E402

HEAD = "a" * 40
MAIN0 = "b" * 40
MAIN1 = "c" * 40
FUSION0 = "f" * 40
FUSION1 = "9" * 40
TREE0 = "e" * 40
TREE1 = "8" * 40
DESTINO = dw_gate.MAIN
FALLO = "tests.test_x > TestX::test_x"
RESUMEN = {"tests": 10, "fallidos": 0, "errores": 0, "saltados": 0,
           "nombres": [], "flaky": 0, "lentos": []}


class FusionadoBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gest = str(base / "gestion")
        os.makedirs(self.gest)
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.root = os.path.join(self.gest, "inbox")
        os.makedirs(self.root)
        self.entry = {"id": "T--PM-x--001", "project": self.project, "branch": "dev/T",
                      "base": MAIN0, "gestion": self.gest, "directory": str(base / "wt"),
                      "session": "ses-T", "linea": None, "ticket": "T"}
        self.pedido = {"id": "G-1", "project": self.project, "sha": HEAD, "root": self.root,
                       "request_id": self.entry["id"], "ticket": "T", "pr": None,
                       "gate_base": DESTINO, "clase": "mejora", "tipo": "entrega",
                       "espera_s": 0.0, "estado": "corriendo"}
        self.main_actual = MAIN0
        self.conflicto = False
        self.fusion_llamadas = []
        for parche in (mock.patch.object(dw_gate, "git", side_effect=self.git),
                       mock.patch.object(dw_gate, "_commit", side_effect=lambda _p, sha: sha),
                       mock.patch.object(dw_gate.fila_merge, "fusion", side_effect=self.fusion),
                       mock.patch.object(gestion, "raiz_gestion", return_value=self.gest)):
            parche.start()
            self.addCleanup(parche.stop)

    def git(self, project, *args):
        if args == ("rev-parse", DESTINO):
            return self.main_actual
        if args == ("rev-parse", "--path-format=absolute", "--git-common-dir"):
            return str(self.gitdir)
        if len(args) == 2 and args[0] == "rev-parse" and args[1].endswith("^{tree}"):
            return {FUSION0: TREE0, FUSION1: TREE1}[args[1].split("^", 1)[0]]
        if args[:1] == ("merge-base",):
            return self.main_actual
        raise AssertionError(f"git inesperado: {args!r}")

    def fusion(self, project, main, head, number, vista):
        self.fusion_llamadas.append((project, main, head, number, vista))
        if self.conflicto:
            raise fila_merge.Conflicto("conflicto de texto simulado")
        return FUSION0 if main == MAIN0 else FUSION1

    def _veredicto(self, resultado, filas):
        """Contexto con el gate de suite doblado, para medir el reuso por árbol."""
        return (
            mock.patch.object(dw_gate, "_verificar_gate", side_effect=resultado),
            mock.patch.object(dw_gate, "_registrar_gate",
                              side_effect=lambda _p, fila: filas.append(fila)),
            mock.patch.object(dw_gate, "_guardar_log"),
            mock.patch.object(dw_gate, "_exigir_junit"),
            mock.patch.object(dw_gate, "_carga_1m", return_value=0.0),
            mock.patch.object(dw_gate.sys, "stdout", new=io.StringIO()),
        )

    def _correr_gate(self, resultado, filas, **kw):
        import contextlib
        with contextlib.ExitStack() as pila:
            for parche in self._veredicto(resultado, filas):
                pila.enter_context(parche)
            return dw_gate.gate(self.project, **kw)


class Criterio1Test(FusionadoBase):
    def test_fusion_roja_hace_roja_la_entrega_sobre_f(self):
        error = ValueError("gate rechazado (1); tests fallidos: " + FALLO)
        with mock.patch.object(dw_gate, "gate", side_effect=error) as gate:
            with self.assertRaises(ValueError) as salida:
                dw_gate._gate_entrega(self.project, HEAD, DESTINO, ticket="T")
        self.assertIn(FALLO, str(salida.exception))
        gate.assert_called_once()
        self.assertEqual(gate.call_args.args[1], FUSION0)
        self.assertEqual(gate.call_args.kwargs["sha_dev"], HEAD)
        self.assertTrue(gate.call_args.kwargs["por_fusion"])
        self.assertEqual(self.fusion_llamadas,
                         [(self.project, MAIN0, HEAD, 0, {"headRefName": "entrega"})])

    def test_worker_rojo_no_escribe_recibo_y_nombra_el_fallo(self):
        error = ValueError("gate rechazado (1); tests fallidos: " + FALLO)
        with mock.patch.object(dw_gate, "gate", side_effect=error) as gate, \
             mock.patch.object(dw_entrega, "pedido_vivo", return_value={"linea": None}), \
             mock.patch.object(dw_entrega, "completar") as completar:
            estado, detalle = gate_cola._ejecutar_entrega(self.pedido)
        self.assertEqual(estado, "rojo")
        self.assertIn(FALLO, detalle)
        gate.assert_called_once()
        self.assertEqual(gate.call_args.args[1], FUSION0)  # el worker gatea F, no el head
        completar.assert_not_called()


class Criterio2Test(FusionadoBase):
    def test_conflicto_no_corre_gate_y_se_informa_como_conflicto(self):
        self.conflicto = True
        with mock.patch.object(dw_gate, "gate") as gate:
            with self.assertRaises(dw_gate.ConflictoEntrega) as salida:
                dw_gate._gate_entrega(self.project, HEAD, DESTINO)
        self.assertIn("conflicto de texto", str(salida.exception))
        gate.assert_not_called()
        with mock.patch.object(dw_gate, "gate") as gate, \
             mock.patch.object(dw_entrega, "pedido_vivo", return_value={"linea": None}):
            estado, detalle = gate_cola._ejecutar(self.pedido)
        self.assertEqual(estado, "error")
        self.assertIn("conflicto de texto", detalle)
        self.assertNotEqual(estado, "rojo")
        gate.assert_not_called()

    def test_entregar_con_conflicto_no_encola_ni_da_recibo(self):
        self.conflicto = True
        with mock.patch.object(dw_entrega, "_validar_entrega", return_value=(self.entry, HEAD)), \
             mock.patch.object(dw_entrega, "_recibo_previo", return_value=None), \
             mock.patch.object(dw_entrega, "completar") as completar, \
             mock.patch.object(gate_cola, "encolar") as encolar:
            with self.assertRaises(fila_merge.Conflicto) as salida:
                dw_entrega.deliver(self.root, self.entry["id"], HEAD, self.entry["directory"])
        self.assertIn("conflicto de texto", str(salida.exception))
        completar.assert_not_called()
        encolar.assert_not_called()

    def test_verde_de_entrega_guarda_fila_cache_con_clave_de_f(self):
        with mock.patch.object(dw_entrega, "_validar_entrega", return_value=(self.entry, HEAD)), \
             mock.patch.object(dw_entrega, "_recibo_previo", return_value=None), \
             mock.patch.object(dw_gate, "_verdes", return_value=True), \
             mock.patch.object(dw_gate, "gate") as gate, \
             mock.patch.object(dw_entrega, "completar", return_value={"commit": HEAD}):
            dw_entrega.deliver(self.root, self.entry["id"], HEAD, self.entry["directory"])
        gate.assert_called_once()
        self.assertEqual(gate.call_args.args[1], FUSION0)
        self.assertEqual(gate.call_args.kwargs["sha_dev"], HEAD)
        self.assertTrue(gate.call_args.kwargs["por_fusion"])


class Criterio3Test(FusionadoBase):
    def test_main_quieto_merge_reusa_el_verde_por_arbol_de_f(self):
        main, fusion, tree = dw_gate._fusion_entrega(self.project, DESTINO, HEAD)
        self.assertEqual((main, fusion, tree), (MAIN0, FUSION0, TREE0))
        dw_gate._verdes(self.project, tree, marcar=True, git=self.git)
        filas = []
        no_correr = mock.Mock(side_effect=AssertionError("la suite no debe correr en el merge"))
        self._correr_gate(no_correr, filas, sha=fusion, gate_base=main, etapa="mergear")
        no_correr.assert_not_called()
        self.assertEqual(len(filas), 1)
        self.assertEqual((filas[0]["resultado"], filas[0]["tree"]), ("cache", TREE0))


class Criterio4Test(FusionadoBase):
    def test_main_avanzado_el_merge_corre_la_suite_completa(self):
        _, fusion_entrega, tree_entrega = dw_gate._fusion_entrega(self.project, DESTINO, HEAD)
        dw_gate._verdes(self.project, tree_entrega, marcar=True, git=self.git)
        self.main_actual = MAIN1  # main avanza entre la entrega y el merge
        _, fusion_merge, tree_merge = dw_gate._fusion_entrega(self.project, DESTINO, HEAD)
        self.assertNotEqual(tree_merge, tree_entrega)
        self.assertFalse(dw_gate._verdes(self.project, tree_merge))

        filas = []
        verificar = mock.Mock(return_value=(0, (RESUMEN, []), "Ran 10 tests in 0.001s\n\nOK\n"))
        self._correr_gate(verificar, filas, sha=fusion_merge, gate_base=MAIN1, etapa="mergear")
        verificar.assert_called_once()
        self.assertEqual(filas[-1]["resultado"], "ok")
        self.assertEqual(filas[-1]["tree"], TREE1)
        self.assertEqual(filas[-1]["tests"]["corridos"], 10)


if __name__ == "__main__":
    unittest.main()
