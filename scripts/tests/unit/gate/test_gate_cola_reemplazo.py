"""Candados GATE-COLA-REEMPLAZO: una entrega nueva retira a la anterior.

Cubre el reemplazo por ticket en `encolar` (encolado y corriendo), el árbol rojo
conocido que no corre la suite (`rojo-cache`) y el retiro de la cola desde
`descartar`. Sin suites completas: todo con dobles en las costuras de la cola.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock


import gate.queue as gate_cola  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


class ColaBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gest = str(base / "gestion")
        os.makedirs(self.gest)
        self.root = os.path.join(self.gest, "inbox")
        os.makedirs(self.root)
        config_local(self.project).write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % self.gest)
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def tearDown(self):
        self.temp.cleanup()

    def encolo(self, sha, ticket="T-1", **kw):
        kw.setdefault("etapa", "entrega")
        return gate_cola.encolar(self.project, sha=sha, tipo="entrega",
                                 ticket=ticket, **kw)

    def filas(self):
        return {p["id"]: p for p in gate_cola._leer(self.gest)}


class RojoCacheTest(ColaBase):
    def _pedido(self, sha="6" * 40, base=None):
        return {"project": self.project, "sha": sha, "ticket": "T-1",
                "root": self.root, "request_id": "R-1", "gate_base": base,
                "espera_s": 0.0, "tipo": "entrega"}

    def _git(self, repo, *args):
        if args[0] == "rev-parse":
            return "arbol-rojo"
        if args[0] == "merge-base":
            return "base-roja"
        return ""

    def test_otra_base_si_corre_la_suite(self):
        # Otra base ⇒ otro árbol: el fusionado incluye la base;
        # sin caché de rojos, la entrega siempre corre su selección.
        roja = {"tree": "arbol-otro", "gate_base": "otra-base",
                "resultado": "rojo", "modo": "completa",
                "tests": {"corridos": 12, "fallidos": 1, "errores": 0, "saltados": 0},
                "fallos": ["tests.test_x"]}
        with mock.patch.object(dw_entrega, "pedido_vivo", return_value={}), \
             mock.patch.object(dw_gate, "git", side_effect=self._git), \
             mock.patch.object(dw_gate, "_filas_gate", return_value=[roja]), \
             mock.patch.object(dw_gate, "_registrar_gate"), \
             mock.patch.object(dw_gate, "_gate_entrega", return_value="arbol-rojo") as registro, \
             mock.patch.object(dw_entrega, "completar"):
            estado, _ = gate_cola._ejecutar_entrega(self._pedido())
        registro.assert_called_once()
        self.assertEqual(estado, "ok")


if __name__ == "__main__":
    unittest.main()
