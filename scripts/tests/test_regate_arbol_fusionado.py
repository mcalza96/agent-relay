#!/usr/bin/env python3
"""REGATE-AFECTADOS-DEL-ARBOL-FUSIONADO · `_gate_regate` elige sobre el árbol que ejecuta.

Repo git real y adapter real: main borra un test que el PR aún ve y toca el
paquete compartido desde el merge-base; G es la punta de main y no es ancestro
del head. Solo se doblan la corrida, el gate de respaldo y el registro.
"""
import contextlib
import io
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import cierre as dw_cierre  # noqa: E402
from tests.integracion import integracion  # noqa: E402
from tests.worktree_fixture import lento  # noqa: E402

_GATE = "python3 -m unittest discover -s scripts/tests"
_COMPARTIDO = "scripts/tests/__init__.py"


@integracion
class RegateArbolFusionadoTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        raiz = Path(temporal.name)
        self.project = str(raiz / "app")
        self.gestion = str(raiz / "gestion")
        os.makedirs(self.gestion)
        tests = Path(self.project, "scripts", "tests")
        tests.mkdir(parents=True)
        self._config(_GATE)
        (tests.parent / "m.py").write_text("VALOR = 1\n", encoding="utf-8")
        (tests / "__init__.py").write_text("", encoding="utf-8")
        (tests / "test_borrado.py").write_text("import m\n", encoding="utf-8")
        (tests / "test_m.py").write_text("import m\n", encoding="utf-8")
        self._git("init", "-qb", "main")
        self._git("add", ".")
        self._commit("base")
        self.base = self._git("rev-parse", "HEAD")
        (tests / "test_borrado.py").unlink()  # main borra el test
        (tests / "__init__.py").write_text("# compartido\n", encoding="utf-8")
        self._commit("main borra test_borrado y toca el compartido")
        self.main = self._git("rev-parse", "HEAD")
        self._git("branch", "pr", self.base)
        self._git("checkout", "-q", "pr")
        (tests.parent / "m.py").write_text("VALOR = 2\n", encoding="utf-8")
        self._commit("pr cambia m")
        self.head = self._git("rev-parse", "HEAD")
        self.es_ancestro = subprocess.run(
            ["git", "-C", self.project, "merge-base", "--is-ancestor", self.main, self.head]).returncode == 0

    def _git(self, *args):
        hecho = subprocess.run(["git", "-C", self.project, *args],
                               check=True, capture_output=True, text=True)
        return hecho.stdout.strip()

    def _commit(self, mensaje):
        self._git("add", "-A")
        self._git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                  "commit", "-qm", mensaje)

    def _config(self, comando, compartidos=()):
        lineas = [f'gestion = "{self.gestion}"', f'gate = "{comando}"', 'junit = "junit.xml"']
        if compartidos:
            lineas.append("compartidos = [" + ", ".join(f'"{c}"' for c in compartidos) + "]")
        Path(self.project, ".scrum.toml").write_text("\n".join(lineas) + "\n", encoding="utf-8")

    def _correr(self, config=None):
        if config is not None:
            self._config(*config)
        self.fusiones, self.selecciones, self.corridas = [], [], []
        self.respaldos, self.filas = [], []
        fusion_real = dw_cierre._fusion_temporal
        seleccion_real = dw_cierre._modulos_afectados

        def fusion(*a, **kw):
            par = fusion_real(*a, **kw)
            self.fusiones.append(par)
            return par

        def seleccion(*a, **kw):
            self.selecciones.append(a)
            return seleccion_real(*a, **kw)

        def correr(proyecto, tip, comando, **kw):
            self.corridas.append({"tip": tip, "comando": comando})
            return 0, "", ({"tests": 1, "failures": 0, "errors": 0, "skipped": 0}, [])

        def respaldo(proyecto, sha, **kw):
            self.respaldos.append({"sha": sha, "kw": kw})
            return "GATE-FUSION"

        fechas = {"GIT_AUTHOR_DATE": "2026-11-27T00:00:00+00:00",
                  "GIT_COMMITTER_DATE": "2026-11-27T00:00:00+00:00"}
        with contextlib.ExitStack() as pila:
            pila.enter_context(patch.dict(os.environ, fechas))
            for nombre, efecto in (("_fusion_temporal", fusion), ("_modulos_afectados", seleccion),
                                   ("_correr_en_temporal", correr), ("gate", respaldo)):
                pila.enter_context(patch.object(dw_cierre, nombre, side_effect=efecto))
            pila.enter_context(patch.object(dw_cierre, "_suite_vacia", return_value=False))
            pila.enter_context(patch.object(dw_cierre, "_carga_1m", return_value=0.0))
            pila.enter_context(patch.object(
                dw_cierre, "_registrar_gate", side_effect=lambda p, f: self.filas.append(f)))
            pila.enter_context(contextlib.redirect_stdout(io.StringIO()))
            dw_cierre._gate_regate(self.project, 1, self.head, self.main, self.main,
                                   "solapamiento", _COMPARTIDO, ticket="REGATE-AFECTADOS")
        self.fusion = (self.fusiones[0][1] if self.fusiones
                       else fusion_real(self.project, self.main, self.head, "regate")[1])
        self.arbol_fusion = set(dw_cierre.git(
            self.project, "ls-tree", "-r", "--name-only", self.fusion).splitlines())

    @lento("repo git real: merge-base, commit-tree y adapter sobre la fusión")
    def test_1_main_borra_un_test_que_el_pr_ve_y_la_fusion_no_lo_envia(self):
        self._correr()
        self.assertEqual(len(self.corridas), 1)
        self.assertNotIn("test_borrado", self.filas[0]["modulos"])
        self.assertIn("test_m", self.filas[0]["modulos"])
        self.assertEqual(self.corridas[0]["tip"], self.fusion)

    @lento("repo git real: merge-base, commit-tree y adapter sobre la fusión")
    def test_2_main_toca_compartido_desde_la_base_y_G_no_es_ancestro_del_head(self):
        self.assertFalse(self.es_ancestro)
        self._correr(config=(_GATE, [_COMPARTIDO]))
        self.assertEqual(len(self.respaldos), 1)
        self.assertEqual(self.respaldos[0]["sha"], self.fusion)
        self.assertEqual(self.corridas, [])

    @lento("repo git real: merge-base, commit-tree y adapter sobre la fusión")
    def test_3_sin_seleccion_reescribible_el_respaldo_gatea_la_fusion(self):
        self._correr(config=("python3 -m unittest", ()))
        self.assertEqual(len(self.respaldos), 1)
        self.assertEqual(self.respaldos[0]["sha"], self.fusion)
        self.assertNotEqual(self.respaldos[0]["sha"], self.head)

    @lento("repo git real: merge-base, commit-tree y adapter sobre la fusión")
    def test_4_todo_modulo_enviado_existe_en_ls_tree_del_commit_ejecutado(self):
        self._correr()
        self.assertTrue(self.filas[0]["modulos"])
        for modulo in self.filas[0]["modulos"]:
            self.assertIn(f"scripts/tests/{modulo}.py", self.arbol_fusion)

    @lento("repo git real: merge-base, commit-tree y adapter sobre la fusión")
    def test_5_una_sola_lista_desde_la_base_sobre_la_fusion(self):
        self._correr()
        self.assertEqual(len(self.selecciones), 1)
        self.assertEqual(self.selecciones[0], (self.project, self.base, self.fusion, "scripts/tests"))


if __name__ == "__main__":
    unittest.main()
