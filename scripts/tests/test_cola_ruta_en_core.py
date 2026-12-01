"""COLA-RUTA-EN-CORE: la ruta de la cola vive en core; el buzón no importa al lanzador.

Candados unitarios (AST, sin procesos): el buzón y los lectores no importan
`lanzar` solo para saber dónde vive la cola, y el reexporte es el mismo objeto.
"""
from __future__ import annotations

import ast
import sys
import unittest
from pathlib import Path

CANDADO_GLOBAL = True

TESTS = Path(__file__).resolve().parent
SCRIPTS = TESTS.parent
REPO = SCRIPTS.parent
sys.path.insert(0, str(SCRIPTS))

import core.paths  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
import launcher.launch as lanzar  # noqa: E402


def _arbol(path: Path) -> ast.AST:
    return ast.parse(path.read_text(encoding="utf-8"), filename=str(path))


def _importa_lanzar(arbol: ast.AST) -> bool:
    """Cualquier `import lanzar` / `from lanzar import …` a cualquier nivel."""
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Import) and any(a.name == "lanzar" for a in nodo.names):
            return True
        if isinstance(nodo, ast.ImportFrom) and nodo.module == "lanzar":
            return True
    return False


def _importa_qdir_de_lanzar(arbol: ast.AST) -> bool:
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.ImportFrom) and nodo.module == "lanzar":
            if any(a.name == "qdir_of" for a in nodo.names):
                return True
    return False


def _fuentes_produccion():
    """`scripts/**/*.py` sin tests: toda la producción que puede armar la ruta."""
    return [p for p in SCRIPTS.rglob("*.py")
            if p.is_file() and "tests" not in p.relative_to(SCRIPTS).parts]


class ColaRutaEnCore(unittest.TestCase):
    def test_inbox_no_importa_lanzar(self):
        self.assertFalse(_importa_lanzar(_arbol(SCRIPTS / "messaging/mailbox.py")),
                         "inbox.py importa lanzar: la arista mailbox -> launcher vuelve")

    def test_un_solo_lugar_arma_la_ruta_de_la_cola(self):
        con_literal = set()
        for path in _fuentes_produccion():
            for nodo in ast.walk(_arbol(path)):
                if isinstance(nodo, ast.Constant) and nodo.value == ".lanzar":
                    con_literal.add(path.relative_to(REPO).as_posix())
        self.assertEqual(con_literal, {"scripts/core/paths.py"},
                         "el literal '.lanzar' debe vivir solo en core/paths.py")

    def test_reexporte_identico(self):
        self.assertIs(lanzar.qdir_of, core.paths.queue_dir)
        self.assertEqual(lanzar.TICK_LOCK, core.paths.TICK_LOCK)

    def test_lectores_de_ruta_no_importan_lanzar(self):
        for nombre in (script("tick_plazo"), script("archivar"), "observe/observe.py",
                       "observe/pulse.py", "sweep/watch.py"):
            with self.subTest(nombre=nombre):
                self.assertFalse(_importa_qdir_de_lanzar(_arbol(SCRIPTS / nombre)))


if __name__ == "__main__":
    unittest.main()
