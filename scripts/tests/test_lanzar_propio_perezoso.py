"""Candados LANZAR-PROPIO-PEREZOSO: importar no lee la config ni congela harnesses.

Unitario, sin procesos: `import lanzar` sobre un árbol sin config lo comprueba
el candado de proceso real (IMPORT-SIN-EFECTOS).
"""
import ast
import sys
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))

import launcher.launch as lanzar  # noqa: E402
import core.roles as roles  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido


class LanzarPropioPerezosoTest(unittest.TestCase):
    def test_lanzar_no_define_PROPIO(self):
        self.assertFalse(hasattr(lanzar, "PROPIO"))
        arbol = ast.parse(script("lanzar").read_text(encoding="utf-8"))
        dentro_de_funcion = set()
        for nodo in ast.walk(arbol):
            if isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                dentro_de_funcion.update(id(hijo) for hijo in ast.walk(nodo))
        module_level = [n for n in ast.walk(arbol)
                        if isinstance(n, ast.Call)
                        and isinstance(n.func, ast.Name) and n.func.id == "propio"
                        and id(n) not in dentro_de_funcion]
        self.assertEqual(module_level, [],
                         "ninguna llamada a propio( a nivel de módulo")

    def test_roles_no_congela_harnesses(self):
        self.assertFalse(hasattr(roles, "HARNESS_CONOCIDOS"))

    def test_harness_declarado_sin_adapters_falla_cerrado(self):
        conf = {"roles": {"dev": {"harness": "x"}}}
        # El doble de la constante emula el conjunto vacío que `roles` congelaba
        # al importar sobre un árbol sin adapters (create=True: ya no existe).
        with mock.patch.object(roles, "harnesses_conocidos", return_value=frozenset()), \
             mock.patch.object(roles, "HARNESS_CONOCIDOS", frozenset(), create=True):
            with self.assertRaisesRegex(ValueError, "harness desconocido"):
                roles._validar(conf, "/config.toml")

    def test_pedido_sin_harness_usa_propio_del_proyecto(self):
        with mock.patch.object(lanzar, "propio", return_value="falso") as doble:
            self.assertEqual(lanzar._dev_config("/proyecto")[0], "falso")
        doble.assert_called_once_with("/proyecto")


if __name__ == "__main__":
    unittest.main()
