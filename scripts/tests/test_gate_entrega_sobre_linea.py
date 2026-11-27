"""Candados GATE-ENTREGA-EN-LINEA: la entrega se mide contra su destino y hereda su rojo.

Unidades con dobles en las costuras del gate (git, suite, caché y recibo):
la cola decide con el mismo veredicto que verá el PM, sin correr suites reales.
El árbol efectivo de una línea se comprueba con git real en test_entrega_sobre_fusion.
"""
import contextlib
import os
import sys
import tempfile
import unittest
from datetime import datetime
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
import gestion  # noqa: E402
from dw import contrato  # noqa: E402
from dw import entrega as dw_entrega  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from dw import repite  # noqa: E402

A = "tests.test_a > TestA::test_a"
B = "tests.test_b > TestB::test_b"
N = "tests.test_n > TestN::test_n"


class DestinoTest(unittest.TestCase):
    def test_el_destino_es_la_linea_o_main(self):
        with mock.patch("dw.nucleo.line", return_value={"branch": "pm/x"}):
            self.assertEqual(dw_gate._destino_entrega("/inbox", {"linea": "x"}),
                             "refs/heads/pm/x")
        self.assertEqual(dw_gate._destino_entrega("/inbox", {}), dw_gate.MAIN)

    def test_entrega_encola_el_destino_como_gate_base(self):
        entry = {"project": "/app", "ticket": "T", "pm": "PM-x", "linea": "x"}
        sha, tree = "d" * 40, "e" * 40
        with mock.patch.object(dw_entrega, "_validar_entrega", return_value=(entry, sha)), \
             mock.patch.object(dw_entrega, "_recibo_previo", return_value=None), \
             mock.patch.object(dw_entrega, "_avisar_base_vieja"), \
             mock.patch.object(dw_entrega._gate, "_verdes", return_value=False), \
             mock.patch.object(dw_entrega, "git", return_value=tree), \
             mock.patch("dw.nucleo.line", return_value={"branch": "pm/x"}), \
             mock.patch.object(gate_cola, "encolar") as encolar:
            dw_entrega.deliver("/inbox", "R-1", sha, "/inbox/wt")
        self.assertEqual(encolar.call_args.kwargs["gate_base"], "refs/heads/pm/x")


class EntregaBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gest = str(base / "gestion")
        os.makedirs(self.gest)
        self.root = os.path.join(self.gest, "inbox")
        os.makedirs(self.root)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s scripts/tests"\n' % self.gest)
        self.sha, self.fusion, self.destino = "d" * 40, "f" * 40, "refs/heads/pm/x"

    def pedido(self, sha=None, gate_base=None):
        return {"project": self.project, "sha": sha or self.sha, "root": self.root,
                "request_id": "T--PM-x--001", "ticket": "T",
                "gate_base": gate_base or self.destino, "espera_s": 0.0,
                "clase": "mejora", "pr": None, "tipo": "entrega"}

    def git(self, repo, *args):
        if args[0] == "rev-parse":
            if args[1].endswith("^{tree}"):
                return "arbol-probado"
            return "h" * 40 if args[1] == self.destino else self.fusion
        if args[0] == "merge-base":
            return "b" * 40
        raise AssertionError(f"git inesperado: {args!r}")

    @contextlib.contextmanager
    def parches(self, fallos, en_destino, *, cache=True, linea=True):
        fila = {"sha": self.fusion, "resultado": "rojo", "fallos": fallos,
                "tree": "otro-arbol"}
        en_destino = {"fallos": en_destino} if cache else None
        with mock.patch.object(dw_entrega, "pedido_vivo",
                               return_value={"linea": "x" if linea else None}), \
             mock.patch("dw.nucleo.line", return_value={"branch": "pm/x"}), \
             mock.patch.object(dw_gate, "git", side_effect=self.git), \
             mock.patch.object(dw_gate, "con_main", return_value=self.fusion) as con_main, \
             mock.patch.object(dw_gate, "_gate_registro",
                               side_effect=ValueError("gate en rojo")) as gate, \
             mock.patch.object(dw_gate, "_filas_gate", return_value=[fila]), \
             mock.patch.object(repite, "rojo_en_arbol", return_value=en_destino) as cache_roja, \
             mock.patch.object(contrato, "junit", return_value="reports/junit.xml"), \
             mock.patch.object(dw_gate, "_correr_en_temporal",
                               return_value=(0, "", ({"nombres": en_destino["fallos"] if cache else []}, []))) as correr, \
             mock.patch.object(dw_entrega, "completar") as completar:
            yield {"con_main": con_main, "gate": gate, "cache": cache_roja,
                   "correr": correr, "completar": completar}


class HerenciaTest(EntregaBase):
    def test_rojo_que_el_destino_ya_traia_escribe_recibo(self):
        # Rojo sin el fix: _ejecutar_entrega devolvía rojo y no escribía recibo.
        with self.parches([B], [B]) as dobles:
            estado, detalle = gate_cola._ejecutar_entrega(self.pedido())
        self.assertEqual(estado, "ok")
        self.assertIn(B, detalle)
        dobles["completar"].assert_called_once_with(
            self.root, "T--PM-x--001", self.sha, rojo_heredado=[B])
        self.assertEqual(dobles["gate"].call_args.args[2], self.destino)
        dobles["gate"].assert_called_once()
        self.assertEqual(dobles["gate"].call_args.kwargs["sha_dev"], self.sha)
        dobles["correr"].assert_not_called()  # la caché del destino bastó

    def test_fallo_nuevo_bloquea_y_solo_se_lista_el_nuevo(self):
        with self.parches([B, N], [B]) as dobles:
            estado, detalle = gate_cola._ejecutar_entrega(self.pedido())
        self.assertEqual(estado, "rojo")
        self.assertIn(N, detalle)
        self.assertNotIn(A + ",", detalle)
        dobles["completar"].assert_not_called()

    def test_sin_cache_recorre_solo_los_modulos_fallidos(self):
        with self.parches([B], [B], cache=False) as dobles:
            # La re-corrida acotada sobre el destino confirma el fallo de B.
            dobles["correr"].return_value = (0, "", ({"nombres": [B]}, []))
            estado, detalle = gate_cola._ejecutar_entrega(self.pedido())
        self.assertEqual(estado, "ok")
        dobles["correr"].assert_called_once()
        argv = dobles["correr"].call_args.args[2]
        self.assertIn("test_b", argv)
        self.assertNotIn("test_a", argv)
        dobles["completar"].assert_called_once_with(
            self.root, "T--PM-x--001", self.sha, rojo_heredado=[B])

    def test_sin_linea_main_verde_un_fallo_del_dev_sigue_en_rojo(self):
        destino = dw_gate.MAIN
        with self.parches([N], [], linea=False) as dobles:
            estado, detalle = gate_cola._ejecutar_entrega(
                self.pedido(gate_base=destino))
        self.assertEqual(estado, "rojo")
        self.assertIn(N, detalle)
        dobles["completar"].assert_not_called()

    def test_dos_entregas_en_cualquier_orden_terminan_con_recibo(self):
        for i, fallos in enumerate(([B], [A])):
            sha = str(i + 1) * 40
            with self.parches(fallos, fallos):
                estado, _ = gate_cola._ejecutar_entrega(self.pedido(sha=sha))
            self.assertEqual(estado, "ok", f"entrega {fallos}")


class LogTest(EntregaBase):
    def test_el_log_del_gate_se_nombra_por_el_sha_del_dev_y_el_inicio(self):
        inicio = "2026-11-27T00:52:03+00:00"
        with mock.patch.object(gestion, "raiz_gestion", return_value=self.gest):
            dw_gate._guardar_log(self.project,
                                 {"sha": self.fusion, "sha_dev": self.sha,
                                  "inicio": inicio, "resultado": "rojo"}, "salida del gate\n")
        logs = Path(self.gest, ".sesiones", "gate-logs")
        compacto = datetime.fromisoformat(inicio).strftime("%Y%m%d%H%M%S")
        self.assertTrue((logs / f"{self.sha[:12]}-{compacto}.log").is_file())
        self.assertFalse((logs / f"{self.fusion[:12]}-{compacto}.log").exists())


if __name__ == "__main__":
    unittest.main()
