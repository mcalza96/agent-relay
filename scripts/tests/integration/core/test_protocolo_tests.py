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
from pathlib import Path

# r3: el descubrimiento por ruta mete `scripts/tests/integration/core` en
# sys.path y deja los paquetes de tests `core`/`dist` en sys.modules, tapando
# los de produccion que `install` reexporta; ademas `scripts/tests` no esta en
# el path. La cabecera ya no toca sys.path ni sys.modules a nivel de modulo:
# un helper quita SOLO las entradas de paquetes de tests y carga
# `worktree_fixture` por ruta (su cabecera pone `scripts/tests` y `scripts`
# en el path, igual que bajo `discover -s scripts/tests`).
import importlib.util


def _preparar_imports():
    for _nombre in ("core", "dist"):
        _mod = sys.modules.get(_nombre)
        _archivo = getattr(_mod, "__file__", "") or ""
        if "/tests/integration/" in _archivo.replace(os.sep, "/"):
            sys.modules.pop(_nombre, None)
    for _ruta in list(sys.path):
        _norm = _ruta.replace(os.sep, "/")
        if "/tests/integration" in _norm or "/tests/unit" in _norm:
            sys.path.remove(_ruta)
    if "worktree_fixture" in sys.modules:
        return
    _raiz = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    _spec = importlib.util.spec_from_file_location(
        "worktree_fixture", os.path.join(_raiz, "worktree_fixture.py"))
    _modulo = importlib.util.module_from_spec(_spec)
    sys.modules["worktree_fixture"] = _modulo
    _spec.loader.exec_module(_modulo)


_preparar_imports()

import tests
from integracion import integracion
from worktree_fixture import lento

TOPE_PERMITIDOS = 3  # censo de entrada 2026-11-20; solo baja


def _lanza():
    """Proceso real fuera del cuerpo del test (T1): el protocolo lo sigue viendo."""
    return subprocess.run(["true"])


def _clases():
    # Dentro de una función: a nivel de módulo, discovery las correría como tests propios.
    class Unitario(unittest.TestCase):
        def test_lanza(self):
            self.assertEqual(_lanza().returncode, 0)

    @integracion
    @lento('proceso real (true) para probar que la marca de integración lo permite')
    class Integracion(unittest.TestCase):
        def test_lanza(self):
            self.assertEqual(_lanza().returncode, 0)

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


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )
