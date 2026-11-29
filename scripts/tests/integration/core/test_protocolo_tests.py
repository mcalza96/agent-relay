"""Candado del protocolo de tests (dueño 2026-11-20).

Un test unitario que lanza un proceso real falla en el acto; uno marcado con
`integracion` puede hacerlo; la lista de excepciones históricas solo se achica
(tope fijo abajo: al borrar líneas, se baja el tope en el mismo commit).
"""
import io
import os
import subprocess
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../.."))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../.."))

import tests  # noqa: E402
from integracion import integracion  # noqa: E402

TOPE_PERMITIDOS = 3  # censo de entrada 2026-11-20; solo baja


def _clases():
    # Dentro de una función: a nivel de módulo, discovery las correría como tests propios.
    class Unitario(unittest.TestCase):
        def test_lanza(self):
            self.assertEqual(subprocess.run(["true"]).returncode, 0)

    @integracion
    class Integracion(unittest.TestCase):
        def test_lanza(self):
            self.assertEqual(subprocess.run(["true"]).returncode, 0)

    return Unitario, Integracion


def _correr(clase):
    resultado = unittest.TextTestRunner(stream=io.StringIO(), verbosity=0).run(
        unittest.defaultTestLoader.loadTestsFromTestCase(clase))
    return resultado


class ProtocoloTestsTest(unittest.TestCase):
    def setUp(self):
        self.antes = dict(tests._actual)
        self.censo, tests._CENSO = tests._CENSO, None  # el candado prueba el modo que falla

    def tearDown(self):
        tests._actual.update(self.antes)
        tests._CENSO = self.censo

    def test_unitario_que_lanza_un_proceso_falla(self):
        r = _correr(_clases()[0])
        self.assertEqual(len(r.errors) + len(r.failures), 1)
        self.assertIn("[protocolo-tests]", (r.errors + r.failures)[0][1])

    def test_integracion_marcada_puede_lanzar(self):
        r = _correr(_clases()[1])
        self.assertTrue(r.wasSuccessful())

    def test_lista_de_excepciones_solo_se_achica(self):
        self.assertLessEqual(len(tests._PERMITIDOS), TOPE_PERMITIDOS)
