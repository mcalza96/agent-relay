"""Candados GATE-ENTREGA-EN-LINEA y ENTREGA-PREVIA-SIMPLE: la previa se mide contra su destino, tal cual.

Unidades con dobles en las costuras del gate (fusión, git, suite, caché y recibo):
la cola decide con el mismo veredicto que verá el PM, sin correr suites reales.
GATE-ENTREGA-FUSIONADO: la previa corre sobre F = fusión(destino, head), sin
heredar rojos; la cola sigue pasando el destino como `gate_base`.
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
from dw import entrega as dw_entrega  # noqa: E402
from dw import gate as dw_gate  # noqa: E402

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
             mock.patch.object(dw_entrega._gate, "_verdes", return_value=False), \
             mock.patch.object(dw_entrega, "git", return_value=tree), \
             mock.patch.object(dw_gate, "_fusion_entrega",
                               return_value=("c" * 40, "f" * 40, tree)), \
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
    def parches(self, error=None, *, linea=True):
        with mock.patch.object(dw_entrega, "pedido_vivo",
                               return_value={"linea": "x" if linea else None}), \
             mock.patch("dw.nucleo.line", return_value={"branch": "pm/x"}), \
             mock.patch.object(dw_gate, "_gate_entrega",
                               side_effect=error, return_value=self.sha) as gate, \
             mock.patch.object(dw_entrega, "completar") as completar:
            yield {"gate": gate, "completar": completar}


class PreviaTest(EntregaBase):
    def test_verde_da_recibo_y_prueba_el_commit_del_dev_tal_cual(self):
        with self.parches() as dobles:
            self.assertEqual(gate_cola._ejecutar_entrega(self.pedido()), ("ok", ""))
        self.assertEqual(dobles["gate"].call_args.args[:3], (self.project, self.sha, self.destino))
        self.assertEqual(dobles["gate"].call_args.kwargs["sha_dev"], self.sha)
        dobles["completar"].assert_called_once_with(self.root, "T--PM-x--001", self.sha)

    def test_rojo_no_da_recibo_y_nombra_los_tests(self):
        error = ValueError(dw_gate._detalle_rechazo(1, [N, B], incremental=True))
        with self.parches(error) as dobles:
            estado, detalle = gate_cola._ejecutar_entrega(self.pedido())
        self.assertEqual(estado, "rojo")
        self.assertIn(N, detalle)
        self.assertIn(B, detalle)
        dobles["completar"].assert_not_called()

    def test_rojo_que_el_destino_ya_traia_tambien_rechaza(self):
        # Sin clasificar heredados: el rojo de la selección nunca escribe recibo.
        with self.parches(ValueError(dw_gate._detalle_rechazo(1, [B], incremental=True)), linea=False) as dobles:
            estado, _ = gate_cola._ejecutar_entrega(self.pedido(gate_base=dw_gate.MAIN))
        self.assertEqual(estado, "rojo")
        dobles["completar"].assert_not_called()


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
