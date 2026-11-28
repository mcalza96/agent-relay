"""Candados LINEA-ROJA-BLOQUEA: rojo real en el head de la línea y tree sin cambios.

Unidades con dobles en las costuras (proyectos, git, caché de rojo y recibo):
ninguna suite real. Los dos candidatos del ticket son `BloqueoTest` (1) y
`EntregaTest` (2).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
import lanzables  # noqa: E402
import linea_roja as lr  # noqa: E402
import proyectos  # noqa: E402
from dw import entrega as dw_entrega  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from dw import nucleo as dw_nucleo  # noqa: E402

HEAD = "a" * 40
TREE = "b" * 40
FALLO = "tests.test_x > TestX::test_x"


def _fila_roja():
    return {"sha": "7" * 40, "tree": TREE, "gate_base": "c" * 40,
            "resultado": "rojo", "modo": "completa",
            "tests": {"corridos": 12, "fallidos": 1, "errores": 0, "saltados": 0},
            "fallos": [FALLO]}


class LineaBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.gest = os.path.join(self.temp.name, "g")
        self.root = os.path.join(self.gest, "inbox")
        os.makedirs(os.path.join(self.root, ".lineas"))
        with open(os.path.join(self.root, ".lineas", "x.json"), "w", encoding="utf-8") as f:
            json.dump({"linea": "x", "pm": "PM-x", "branch": "pm/x"}, f)
        self.repo = os.path.join(self.temp.name, "app")
        os.makedirs(self.repo)
        self.llamadas = []

    def git(self, repo, *args):
        self.llamadas.append(args)
        if args[0] == "rev-parse":
            return HEAD if args[1] == "refs/heads/pm/x" else TREE if args[1] == f"{HEAD}^{{tree}}" else ""
        return ""

    def registros(self):
        return mock.patch.object(proyectos, "leer", return_value={
            self.repo: {"repo": self.repo, "gestion": self.gest}})


class ConsultaTest(LineaBase):
    def consulta(self, roja):
        with self.registros(), \
             mock.patch.object(dw_nucleo, "git", side_effect=self.git), \
             mock.patch("dw.repite.rojo_en_arbol", return_value=roja):
            return lr.linea_roja(self.gest, "x")

    def test_rojo_real_sobre_el_tree_del_head_devuelve_el_motivo(self):
        self.assertEqual(self.consulta(_fila_roja()), "línea x roja")
        self.assertIn(("rev-parse", f"{HEAD}^{{tree}}"), self.llamadas)

    def test_sin_rojo_real_no_bloquea(self):
        self.assertIsNone(self.consulta(None))

    def test_sin_linea_no_consulta_nada(self):
        self.assertIsNone(lr.linea_roja(self.gest, ""))
        self.assertEqual(self.llamadas, [])


class BloqueoTest(LineaBase):
    def setUp(self):
        super().setUp()
        os.makedirs(os.path.join(self.gest, "epic-Q", "tickets"))
        cabecera = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n")
        with open(os.path.join(self.gest, "epic-Q", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + cabecera
                    + "| QQ-A algo | pm/x | - | pending | - | - | 2026-11-27T12:00:00-03:00 |\n")
        with open(os.path.join(self.gest, "epic-Q", "tickets", "QQ-A.md"), "w", encoding="utf-8") as f:
            f.write("# QQ-A\n\n## Files\n\n- `scripts/a.py`\n")
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"id": "ses-x", "harness": "opencode"}}, f)

    def motivo(self, roja):
        with self.registros(), \
             mock.patch.object(dw_nucleo, "git", side_effect=self.git), \
             mock.patch("dw.repite.rojo_en_arbol", return_value=roja):
            filas = lanzables._evaluar_sin_cupo(self.gest)
        return {r["ticket"]: r["motivo"] for r in filas}["QQ-A"]

    def test_linea_con_rojo_real_no_es_lanzable(self):
        self.assertEqual(self.motivo(_fila_roja()), "línea x roja")

    def test_linea_sin_rojo_sigue_lanzable(self):
        self.assertIsNone(self.motivo(None))


class EntregaTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.project = os.path.join(self.temp.name, "app")
        os.makedirs(self.project)
        self.gest = os.path.join(self.temp.name, "g")
        self.root = os.path.join(self.gest, "inbox")
        os.makedirs(self.root)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s scripts/tests"\n' % self.gest)
        self.sha = "d" * 40
        self.destino = "refs/heads/pm/x"

    def pedido(self):
        return {"project": self.project, "sha": self.sha, "root": self.root,
                "request_id": "T--PM-x--001", "ticket": "T", "gate_base": self.destino,
                "espera_s": 0.0, "clase": "mejora", "pr": None, "tipo": "entrega"}

    def git(self, repo, *args, arbol_destino=TREE):
        if args[0] == "rev-parse":
            if args[1] == f"{self.sha}^{{tree}}":
                return TREE
            if args[1] == f"{self.destino}^{{tree}}":
                return arbol_destino
            return HEAD
        if args[0] == "merge-base":
            return "c" * 40
        raise AssertionError(f"git inesperado: {args!r}")

    def ejecutar(self, arbol_destino=TREE):
        filas = []
        with mock.patch.object(dw_entrega, "pedido_vivo", return_value={"linea": "x"}), \
             mock.patch.object(dw_nucleo, "line", return_value={"branch": "pm/x"}), \
             mock.patch.object(dw_gate, "git", side_effect=lambda p, *a: self.git(p, *a, arbol_destino=arbol_destino)), \
             mock.patch.object(dw_gate, "_filas_gate", return_value=[_fila_roja()]), \
             mock.patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: filas.append(f)), \
             mock.patch.object(dw_gate, "_gate_registro",
                               side_effect=AssertionError("no debe correr la suite")), \
             mock.patch.object(dw_entrega, "completar") as completar:
            estado, detalle = gate_cola._ejecutar_entrega(self.pedido())
        return estado, detalle, filas, completar

    def test_tree_igual_al_head_rojo_no_se_informa_rojo_cache(self):
        estado, detalle, filas, completar = self.ejecutar()
        self.assertEqual(estado, "ok")
        self.assertNotIn("rojo-cache", (estado, detalle))
        self.assertIn("sin cambios sobre línea roja", detalle)
        self.assertEqual(filas[-1]["resultado"], "sin-cambios")
        self.assertIn("sin cambios sobre línea roja", filas[-1]["motivo"])
        completar.assert_called_once_with(self.root, "T--PM-x--001", self.sha,
                                          rojo_heredado=[FALLO])

    def test_tree_distinto_del_head_sigue_siendo_rojo_cache(self):
        estado, detalle, filas, completar = self.ejecutar(arbol_destino="otro-arbol")
        self.assertEqual(estado, "rojo-cache")
        self.assertEqual(filas[-1]["resultado"], "rojo-cache")
        self.assertIn(FALLO, detalle)
        completar.assert_not_called()


if __name__ == "__main__":
    unittest.main()
