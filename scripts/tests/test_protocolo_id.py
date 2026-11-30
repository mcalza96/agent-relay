"""PROTOCOLO-ID: el permiso de procesos reconoce el test con o sin prefijo `tests.`.

Un test invocado como paquete tiene id `tests.<módulo>.<Clase>.<método>`; invocado
como módulo, `<módulo>.<Clase>.<método>`. La lista de procesos permitidos usa la
segunda forma. El guard debe normalizar el id antes de compararlo, sin agrandar
la lista: una clase permitida pasa en ambos casos, una no permitida falla en
ambos.
"""
import unittest
from unittest import mock

try:
    import tests  # noqa: E402  (el paquete instala el guard al importarse)
except ImportError:  # módulo suelto desde scripts/tests/: `scripts/` no está en sys.path
    import os
    import sys
    sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    import tests  # noqa: E402


class ProtocoloIdTest(unittest.TestCase):
    """Candados del chokepoint `_popen_vigilado`, sin lanzar procesos reales."""

    def setUp(self):
        self.antes = dict(tests._actual)
        self.censo, tests._CENSO = tests._CENSO, None  # modo que falla, no censo

    def tearDown(self):
        tests._actual.update(self.antes)
        tests._CENSO = self.censo

    def _error(self, id_test):
        """Devuelve el mensaje de rechazo del guard, o None si lo dejó pasar."""
        tests._actual["id"] = id_test
        tests._actual["integracion"] = False
        with mock.patch.object(tests, "_popen_original") as original:
            try:
                tests._popen_vigilado(object(), ["true"])
            except AssertionError as exc:
                return str(exc)
            self.assertEqual(original.call_count, 1)
        return None

    def test_permitido_con_prefijo_puede_lanzar(self):
        # Rojo sin el fix: hoy el id `tests.unit.launcher.test_ejec_dp...` no calza y el guard
        # rechaza a una clase que está en procesos_permitidos.txt.
        self.assertIsNone(
            self._error("tests.unit.launcher.test_ejec_dp.OportunidadesTest.test_lanza"))

    def test_permitido_sin_prefijo_puede_lanzar(self):
        self.assertIsNone(
            self._error("unit.launcher.test_ejec_dp.OportunidadesTest.test_lanza"))

    def test_no_permitido_con_prefijo_falla(self):
        error = self._error("tests.test_otro_modulo.OtraClase.test_lanza")
        self.assertIsNotNone(error)
        self.assertIn("[protocolo-tests]", error)

    def test_no_permitido_sin_prefijo_falla(self):
        error = self._error("test_otro_modulo.OtraClase.test_lanza")
        self.assertIsNotNone(error)
        self.assertIn("[protocolo-tests]", error)
