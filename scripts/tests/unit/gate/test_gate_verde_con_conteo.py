"""Candados GATE-RESULTADO-UNICO: sin resultados no es verde, con JUnit declarado.

Un solo predicado (`dw_gate.verde`) para la caché por árbol y la vía sin
regate: una completa con `tests: null` y `junit` declarado no marca ni se
reutiliza. Sin `junit` el gate da error y no deja veredicto (JUNIT-OBLIGATORIO).
Todo con dobles: ni suite real ni gestión real.
"""
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from gate import runner as dw_gate  # noqa: E402
from core import receipt_contract as contrato  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

SHA = "a" * 40
TREE = "t" * 40
G = "b" * 40
MAIN = "c" * 40
MB = "1" * 40
CONTEO = {"corridos": 3, "fallidos": 0, "errores": 0, "saltados": 0}


class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        Path(self.project).mkdir()
        self.config(junit=True)
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.gates = self.gestion / ".sesiones" / dw_gate.GATES
        self.cola = self.gestion / ".sesiones" / gate_cola.COLA
        self.pr = 371

    def config(self, junit=True):
        lineas = [f'gestion = "{self.gestion}"',
                  'gate = "python3 -m unittest discover -s scripts/tests"']
        if junit:
            lineas.append('junit = "reports/junit.xml"')
        config_local(self.project).write_text("\n".join(lineas) + "\n")

    def _git(self, project, *args):
        a = list(args)
        if a[:1] == ["rev-parse"] and a[1].endswith("^{tree}"):
            return TREE
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return str(self.gitdir)
        if a[:1] == ["rev-parse"] and a[1] == "refs/remotes/origin/main":
            return MAIN
        if a[:1] == ["merge-base"]:
            return MB
        if a[:1] == ["diff"]:
            return ""
        raise AssertionError(f"git inesperado: {a}")

    def _ancestor(self, project, older, newer):
        return True

    def _fila(self, **campos):
        fila = {"proyecto": os.path.basename(os.path.abspath(self.project)),
                "sha": SHA, "pr": self.pr}
        fila.update(campos)
        with self.gates.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        return fila

    def _filas(self):
        if not self.gates.is_file():
            return []  # el error de configuración no deja fila de resultado
        return [json.loads(l) for l in self.gates.read_text(encoding="utf-8").splitlines() if l.strip()]

    def _correr(self, codigo=0, politica=None, salida=""):
        """Corre el gate real con la suite doblada; devuelve (mensaje, fila)."""
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s), \
             patch.object(dw_gate, "_verificar_gate", return_value=(codigo, politica, salida)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            try:
                dw_gate.gate(self.project, SHA, ticket="GATE-RESULTADO-UNICO", pr=self.pr)
                mensaje = None
            except ValueError as exc:
                mensaje = str(exc)
        filas = self._filas()
        return mensaje, (filas[-1] if filas else None)


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class PredicadoTest(Fixture):
    def test_verde_rechaza_completa_sin_conteo_y_acepta_sin_capacidad(self):
        self.assertTrue(dw_gate.verde({"resultado": "ok", "sha": SHA,
                                       "modo": "completa", "tests": CONTEO}))
        self.assertTrue(dw_gate.verde({"resultado": "ok-incremental", "sha": SHA,
                                       "tests": CONTEO}))
        self.assertTrue(dw_gate.verde({"resultado": "ok", "sha": SHA,
                                       "modo": "completa", "tests": None,
                                       "sin": ["resultados"]}))
        self.assertFalse(dw_gate.verde({"resultado": "ok", "sha": SHA,
                                        "modo": "completa", "tests": None}))
        self.assertFalse(dw_gate.verde({"resultado": "cache", "sha": SHA, "tests": CONTEO}))
        self.assertFalse(dw_gate.verde({"resultado": "rojo", "sha": SHA, "tests": CONTEO}))
        self.assertFalse(dw_gate.verde({"resultado": "ok", "tests": CONTEO}))






@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class ReutilizacionTest(Fixture):
    def test_fila_historica_no_se_reutiliza_por_arbol(self):
        (self.gitdir / "scrum-gate-verde").write_text(TREE + "\n")
        self._fila(resultado="ok", modo="completa", tree=TREE, tests=None,
                   duracion_s=0, gate_base=G)
        with patch.object(dw_gate, "git", side_effect=self._git):
            self.assertFalse(dw_gate._verdes(self.project, TREE))



if __name__ == "__main__":
    unittest.main()
