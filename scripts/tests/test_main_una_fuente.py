#!/usr/bin/env python3
"""MAIN-UNA-FUENTE: qué ref es main se decide en `core/main.py`, una sola vez.

Candado global por AST sobre los módulos de producción de `scripts/` (sin
`tests/`): ninguna de las seis grafías de main aparece como literal fuera de
la primitiva. Una clave de mapeo (`d['main']`) es un dato, no una decisión de
ref, y por eso no cuenta. Los test dejan el main local distinto del remoto:
lo que antes pasaba porque los dos eran iguales ahora tiene que pasar por la
primitiva.
"""

from __future__ import annotations

AFINIDAD = "arbol"  # el gate junta a los consumidores del árbol en un worker

import ast
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
SCRIPTS = TESTS.parent
sys.path.insert(0, str(SCRIPTS))

from core import main as refmain  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
from worktree import close as cierre  # noqa: E402

GRAFIAS = frozenset({
    "refs/heads/main",
    "origin/main",
    "refs/remotes/origin/main",
    "main",
    "origin/main^{tree}",
    "refs/remotes/origin/main^{commit}",
})


class _ClavesDeMapeo(ast.NodeVisitor):
    """Las claves de dict y los índices no eligen la ref: son datos del tablero."""

    def __init__(self):
        self.omitir: set[int] = set()

    def visit_Dict(self, nodo):
        for clave in nodo.keys:
            if isinstance(clave, ast.Constant):
                self.omitir.add(id(clave))
        self.generic_visit(nodo)

    def visit_Subscript(self, nodo):
        if isinstance(nodo.slice, ast.Constant):
            self.omitir.add(id(nodo.slice))
        self.generic_visit(nodo)


def grafias_en(ruta: Path) -> list[tuple[int, str]]:
    """(línea, grafía) de los literales prohibidos en un módulo de producción."""
    arbol = ast.parse(ruta.read_text(encoding="utf-8"))
    claves = _ClavesDeMapeo()
    claves.visit(arbol)
    return sorted((n.lineno, n.value) for n in ast.walk(arbol)
                  if isinstance(n, ast.Constant) and isinstance(n.value, str)
                  and n.value in GRAFIAS and id(n) not in claves.omitir)


def produccion(raiz: Path) -> list[Path]:
    """Módulos de producción: `scripts/` sin `tests/` ni la propia primitiva."""
    return [p for p in sorted(raiz.rglob("*.py"))
            if "tests" not in p.relative_to(raiz).parts
            and "__pycache__" not in p.relative_to(raiz).parts
            and not (p.parent.name == "core" and p.name == "main.py")]


class Primitiva(unittest.TestCase):
    def test_la_primitiva_da_la_ref_el_sha_y_los_nombres_de_escritura(self):
        self.assertEqual(refmain.REF, "refs/remotes/origin/main")
        self.assertEqual(refmain.REMOTO, "origin/main")
        self.assertEqual(refmain.LOCAL, "refs/heads/main")
        self.assertEqual(refmain.NOMBRE, "main")
        self.assertEqual(refmain.ARBOL, "origin/main^{tree}")
        self.assertEqual(refmain.COMMIT, "refs/remotes/origin/main^{commit}")


class Candado(unittest.TestCase):
    def test_el_arbol_real_no_tiene_grafias_fuera_de_la_primitiva(self):
        encontradas = [(str(p.relative_to(SCRIPTS)), lin, g)
                       for p in produccion(SCRIPTS)
                       for lin, g in grafias_en(p)]
        self.assertEqual(encontradas, [])

    def test_el_candado_falla_con_cualquiera_de_las_seis_grafias(self):
        # Si el detector no viera alguna grafía, el candado no sería tal:
        # sobre la base anterior encuentra estas mismas cadenas en 29 módulos.
        for grafia in sorted(GRAFIAS, key=len):
            with self.subTest(grafia=grafia), tempfile.TemporaryDirectory() as tmp:
                ruta = Path(tmp) / "modulo.py"
                ruta.write_text(f"REF = {grafia!r}\n", encoding="utf-8")
                self.assertEqual(grafias_en(ruta), [(1, grafia)])

    def test_una_clave_de_datos_no_cuenta_como_grafia(self):
        with tempfile.TemporaryDirectory() as tmp:
            ruta = Path(tmp) / "modulo.py"
            ruta.write_text("AV = {'main': 1}\nX = AV['main']\n", encoding="utf-8")
            self.assertEqual(grafias_en(ruta), [])

    def test_sin_alias_local_en_cierre(self):
        texto = (SCRIPTS / "worktree/close.py").read_text(encoding="utf-8")
        self.assertNotIn("con_local", texto)


@integracion
@lento('usa git real con un remoto bare: main local distinto de origin/main')
class ConMainLocalAtrasado(unittest.TestCase):
    """El main local del checkout compartido no puede decidir nada."""

    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.temp = Path(temporal.name)
        self.project = self.temp / "app"
        self.project.mkdir()
        self.bare = self.temp / "origin.git"

        def git(*args, repo=None, check=True):
            return subprocess.run(["git", "-C", str(repo or self.project), *args],
                                  capture_output=True, text=True, check=check).stdout.strip()

        self.git = git
        git("init", "-q", "-b", "main")
        git("config", "user.name", "Fixture")
        git("config", "user.email", "fixture@example.invalid")
        (self.project / "base.txt").write_text("base\n")
        git("add", ".")
        git("commit", "-qm", "base")
        self.base = git("rev-parse", "HEAD")
        subprocess.run(["git", "init", "-q", "--bare", str(self.bare)], check=True,
                       capture_output=True)
        git("remote", "add", "origin", str(self.bare))
        git("push", "-q", "origin", "main")

        # Un segundo clon empuja el avance real: origin/main queda en B.
        otro = self.temp / "otro"
        subprocess.run(["git", "clone", "-q", str(self.bare), str(otro)], check=True,
                       capture_output=True)
        git("config", "user.name", "Fixture", repo=otro)
        git("config", "user.email", "fixture@example.invalid", repo=otro)
        (otro / "remoto.txt").write_text("remoto\n")
        git("add", ".", repo=otro)
        git("commit", "-qm", "avance remoto", repo=otro)
        git("push", "-q", "origin", "main", repo=otro)
        git("fetch", "-q", "origin", "main")
        self.remoto = git("rev-parse", refmain.REF)

        # El checkout compartido sigue en un commit propio, no sincronizado.
        (self.project / "local.txt").write_text("local\n")
        git("add", ".")
        git("commit", "-qm", "avance local")
        self.local = git("rev-parse", "HEAD")
        git("update-ref", "refs/heads/pm/integrada", self.remoto)
        git("update-ref", "refs/heads/pm/local", self.local)
        self.assertNotEqual(self.remoto, self.local)

    def test_la_sha_es_la_del_ref_remoto(self):
        self.assertEqual(refmain.sha(str(self.project)), self.remoto)

    def test_linea_en_main_ignora_el_main_local(self):
        self.assertEqual(inbox._linea_en_main(str(self.project), "pm/integrada", self.base),
                         self.remoto)
        self.assertIsNone(inbox._linea_en_main(str(self.project), "pm/local", self.base))

    def test_main_linea_del_lanzador_es_el_remoto(self):
        self.assertEqual(lanzar._main_linea(str(self.project)), self.remoto)

    def test_en_main_de_cierre_ignora_un_commit_solo_local(self):
        self.assertTrue(cierre._en_main(str(self.project), self.remoto))
        self.assertFalse(cierre._en_main(str(self.project), self.local))


if __name__ == "__main__":
    unittest.main()
