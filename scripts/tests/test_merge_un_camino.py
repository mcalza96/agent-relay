"""Candado MERGE-UN-CAMINO (paso 6 de GATE-SIMPLE): mergear tiene un solo camino.

Los atajos del regate (vía sin regate, regate encolado, candados globales sobre la
fusión, `_al_dia` y el retoque del PO) murieron con FILA-MERGE-ARBOL-EXACTO. Este
candado falla mientras alguno de esos nombres exista como identificador en `scripts/`
(definición, uso, import o atributo); los textos de mensajes y comentarios no cuentan.
Y `mergear` llama a `gate()` una sola vez.
"""
import ast
import sys
import unittest
from pathlib import Path

CANDADO_GLOBAL = True  # recorre scripts/: el gate incremental lo corre siempre
SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import indice_arbol  # noqa: E402 — SUITE-RAPIDA-A: índice único del árbol real

ELIMINADOS = frozenset({
    "_via_sin_regate", "_gate_regate", "_RegatePendiente", "_encolar_regate",
    "_candados_globales_fusion", "_gate_base_de", "_al_dia", "retoque",
})


def _nombres(arbol: ast.AST):
    for n in ast.walk(arbol):
        if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            yield n.name, n.lineno
        elif isinstance(n, ast.Name):
            yield n.id, n.lineno
        elif isinstance(n, ast.Attribute):
            yield n.attr, n.lineno
        elif isinstance(n, ast.alias):
            yield (n.asname or n.name).split(".")[-1], getattr(n, "lineno", 0)
        elif isinstance(n, ast.arg):
            yield n.arg, n.lineno


class MergeUnCaminoTest(unittest.TestCase):
    def test_ningun_atajo_eliminado_existe_en_scripts(self):
        # Este archivo nombra los símbolos en ELIMINADOS: se salta a sí mismo.
        # SUITE-RAPIDA-A: archivos y AST salen del índice único (mismo
        # conjunto ordenado y mismo parse que el rglob directo).
        vivos = []
        for ruta in indice_arbol.rutas_py():
            if ruta == Path(__file__).resolve():
                continue
            arbol = indice_arbol.arbol_de(ruta)
            vivos += [f"{ruta.relative_to(SCRIPTS)}:{linea} {nombre}"
                      for nombre, linea in _nombres(arbol) if nombre in ELIMINADOS]
        self.assertEqual(vivos, [], "atajos de merge que deben seguir borrados")

    def test_mergear_llama_a_gate_una_sola_vez(self):
        fuente = (SCRIPTS / "worktree/close.py").read_text(encoding="utf-8")
        llamadas = [n for n in ast.walk(ast.parse(fuente))
                    if isinstance(n, ast.Call) and isinstance(n.func, ast.Name) and n.func.id in ("gate", "gate_heredando")]  # MERGE-ROJO-DE-BASE: la puerta pasa `gate` a gate_heredando
        self.assertEqual(len(llamadas), 1, "mergear debe tener una sola llamada a gate()")


if __name__ == "__main__":
    unittest.main()
