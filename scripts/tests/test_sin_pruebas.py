"""Candado: cada módulo test_*.py debe aportar casos al loader de unittest."""
import os
import sys
import tempfile
import unittest


CANDADO_GLOBAL = True
TESTS_DIR = os.path.dirname(os.path.abspath(__file__))


def modulos_sin_casos(directorio):
    """Devuelve nombres de módulos test_*.py cuyo loader no produce casos."""
    nombres = []
    for archivo in sorted(os.listdir(directorio)):
        if not (archivo.startswith("test_") and archivo.endswith(".py")):
            continue
        nombre = archivo[:-3]
        suite = unittest.defaultTestLoader.loadTestsFromName(nombre)
        if suite.countTestCases() == 0:
            nombres.append(nombre)
    return nombres


def _modulos_sin_casos_en(directorio):
    """Carga módulos desde el directorio indicado, como hace el candado real."""
    directorio = os.path.abspath(directorio)
    sys.path.insert(0, directorio)
    try:
        return modulos_sin_casos(directorio)
    finally:
        sys.path.remove(directorio)


class SinPruebasTest(unittest.TestCase):
    def test_rechaza_modulo_con_solo_docstring_y_constante(self):
        with tempfile.TemporaryDirectory() as directorio:
            with open(os.path.join(directorio, "test_vacio.py"), "w", encoding="utf-8") as archivo:
                archivo.write('"""Módulo sin casos."""\nVALOR = 1\n')
            self.assertEqual(_modulos_sin_casos_en(directorio), ["test_vacio"])

    def test_cuenta_casos_de_clases_heredadas_e_importadas(self):
        with tempfile.TemporaryDirectory() as directorio:
            with open(os.path.join(directorio, "casos.py"), "w", encoding="utf-8") as archivo:
                archivo.write(
                    "import unittest\n"
                    "class Base(unittest.TestCase):\n"
                    "    def test_heredado(self): self.assertTrue(True)\n"
                    "class Intermedia(Base): pass\n"
                    "class Importado(unittest.TestCase):\n"
                    "    def test_importado(self): self.assertTrue(True)\n"
                )
            with open(os.path.join(directorio, "test_heredado.py"), "w", encoding="utf-8") as archivo:
                archivo.write("from casos import Intermedia\n")
            with open(os.path.join(directorio, "test_importado.py"), "w", encoding="utf-8") as archivo:
                archivo.write("from casos import Importado\n")
            self.assertEqual(_modulos_sin_casos_en(directorio), [])

    def test_suite_actual_tiene_casos_en_todos_los_modulos(self):
        self.assertEqual(modulos_sin_casos(TESTS_DIR), [])
