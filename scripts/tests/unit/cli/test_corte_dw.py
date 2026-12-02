"""Candado CORTE-DW: los tests parchan los módulos dw donde se usa cada función.

Tras el corte, cada módulo dw tiene su propio binding (`from .otro import f`).
Parchear `dev_worktree.f` no afecta las llamadas que hacen los módulos, así que
un `patch.object(dw, X)` sobre el alias de dev_worktree es un parche sin efecto,
salvo el puente de lanzar.py (esos nombres sí se leen como `dev_worktree.X` en
tiempo de ejecución). Este candado falla si algún parche apunta a un nombre que
`dev_worktree` solo reexporta.
"""
import ast
import importlib
import importlib.util
import re
import sys
import unittest
from pathlib import Path

AQUI = Path(__file__).resolve().parents[2]
SCRIPTS = AQUI.parent

import cli.dev_worktree as _dw  # noqa: E402 -- solo para inspeccionar su superficie
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

# Candado global: mira toda la suite o todo el árbol; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

MODULOS = ("aprobaciones", "cierre", "entrega", "gate", "integrable", "lineas", "nucleo", "preview", "registro")
# Puente para lectores en tiempo de ejecución (ver dev_worktree.py): únicos
# patch.object(dw, ...) permitidos sobre el alias de dev_worktree.
PUENTE = {"prepare", "metadata", "lane", "SOLO_LECTURA", "close_sin_merge_command",
          "pm_line", "line"}


def superficie_dev_worktree():
    arbol = ast.parse(script("dev_worktree").read_text(encoding="utf-8"))
    definidos, importados = set(), {}
    for nodo in arbol.body:
        if isinstance(nodo, (ast.FunctionDef, ast.AsyncDef if False else ast.FunctionDef,
                             ast.AsyncFunctionDef, ast.ClassDef)):
            definidos.add(nodo.name)
        elif isinstance(nodo, (ast.Assign, ast.AnnAssign)):
            tgts = nodo.targets if isinstance(nodo, ast.Assign) else [nodo.target]
            definidos.update(t.id for t in tgts if isinstance(t, ast.Name))
        elif isinstance(nodo, ast.Import):
            for a in nodo.names:
                importados[a.asname or a.name.split(".")[0]] = ("modulo", a.name)
        elif isinstance(nodo, ast.ImportFrom):
            for a in nodo.names:
                importados[a.asname or a.name] = ("desde", nodo.module or "")
    return definidos, importados


class CorteDwTest(unittest.TestCase):
    def test_dev_worktree_solo_expone_main_y_puente(self):
        definidos, importados = superficie_dev_worktree()
        self.assertEqual(definidos, {"main"}, definidos)
        for nombre, (forma, origen) in sorted(importados.items()):
            if forma == "modulo":
                continue
            if origen in ("dw", "worktree"):  # ESTRUCTURA: el paquete dw pasó a worktree
                self.assertIn(nombre.lstrip("_"), MODULOS, nombre)
            elif origen.startswith(("dw.", "worktree.")):
                self.assertIn(nombre, PUENTE, nombre)
            elif origen in ("__future__",):
                continue
            else:
                self.assertIn(origen, ("argparse", "json", "os", "sys"), (nombre, origen))

    def test_sin_patch_a_dev_worktree_fuera_del_puente(self):
        culpables = []
        for path in sorted(AQUI.glob("test_*.py")):
            texto = path.read_text()
            alias = set()
            for m in re.finditer(r"^import dev_worktree as (\w+)", texto, flags=re.M):
                alias.add(m.group(1))
            alias.add("dev_worktree")
            for i, linea in enumerate(texto.splitlines(), 1):
                m = re.search(r"patch\.object\(\s*(\w+)\s*,\s*[\"'](\w+)[\"']", linea)
                if m and m.group(1) in alias and m.group(2) not in PUENTE:
                    culpables.append(f"{path.name}:{i}: patch.object({m.group(1)}, {m.group(2)})")
        self.assertEqual(culpables, [], "parches sin efecto sobre dev_worktree")

    def test_parches_resuelven_en_su_modulo(self):
        faltan = []
        for path in sorted(AQUI.glob("test_*.py")):
            texto = path.read_text()
            for m in re.finditer(r"^from dw import (\w+) as (\w+)", texto, flags=re.M):
                modulo, alias = m.group(1), m.group(2)
                if importlib.util.find_spec(f"dw.{modulo}") is None:
                    faltan.append(f"{path.name}: dw.{modulo} no importa")
                    continue
                objetivo = importlib.import_module(f"dw.{modulo}")
                for n in re.finditer(rf"patch\.object\(\s*{re.escape(alias)}\s*,\s*[\"'](\w+)[\"']",
                                     texto):
                    if not hasattr(objetivo, n.group(1)):
                        faltan.append(f"{path.name}: {alias}.{n.group(1)} no existe en dw.{modulo}")
        self.assertEqual(faltan, [])


if __name__ == "__main__":
    unittest.main()
