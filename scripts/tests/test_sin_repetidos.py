"""Candado QTEST-1 (2026-11-18): la suite no corre dos veces el mismo test ni tiene aserciones que
pasan siempre. Antes 55 tests corrían dos veces: subclases que heredaban los test_* con la misma
preparación. Reemplaza al detector AST de 622 líneas (decisión del dueño): aquí se cuenta lo que
discovery realmente ejecuta, sin modelar herencia, y falla en vez de solo avisar."""
import ast
import collections
import glob
import os
import unittest

# Candado global: mira toda la suite o todo el árbol; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

AQUI = os.path.dirname(os.path.abspath(__file__))
CONSTANTES = {"assertTrue", "assertFalse", "assertIsNotNone", "assertIsNone"}


def casos(suite):
    for x in suite:
        yield from casos(x) if isinstance(x, unittest.TestSuite) else [x]


class SinRepetidosTest(unittest.TestCase):
    def test_ningun_metodo_corre_dos_veces(self):
        corridas = collections.Counter()
        for caso in casos(unittest.defaultTestLoader.discover(AQUI)):
            f = getattr(type(caso), caso._testMethodName, None)
            if f is not None:
                corridas[f"{f.__module__}.{f.__qualname__}"] += 1
        repetidos = sorted(n for n, veces in corridas.items() if veces > 1)
        self.assertEqual(repetidos, [], "test heredado que discovery recoge otra vez: comparte la "
                         "fixture con un mixin sin test_* en vez de heredar la clase de tests")

    def test_sin_aserciones_constantes(self):
        triviales = []
        for ruta in sorted(glob.glob(os.path.join(AQUI, "test_*.py"))):
            with open(ruta, encoding="utf-8") as f:
                arbol = ast.parse(f.read())
            for n in ast.walk(arbol):
                constante = (isinstance(n, ast.Assert) and isinstance(n.test, ast.Constant)) or (
                    isinstance(n, ast.Call) and getattr(n.func, "attr", None) in CONSTANTES
                    and n.args and isinstance(n.args[0], ast.Constant))
                if constante:
                    triviales.append(f"{os.path.basename(ruta)}:{n.lineno}")
        self.assertEqual(triviales, [])


if __name__ == "__main__":
    unittest.main()
