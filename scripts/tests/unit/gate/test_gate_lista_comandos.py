"""RUST-02: el gate acepta una lista de comandos, cada uno con su JUnit.

Una fase por comando (Python, nextest, clippy); el veredicto une los JUnit
declarados (`junit = [...]`) y es rojo si alguna fase falla. Unitario con
dobles sobre el núcleo: ni git ni procesos (el `git` y `_correr_en_temporal`
son dobles; el JUnit lo escribe el doble en un temporal).
"""
import io
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest.mock import patch

from gate import runner as gate  # noqa: E402

import importlib.util as _ilu  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
# Bajo `unit/` no se toca `sys.path` (test_reglas_tests): el adapter se carga
# por ruta, igual que en `test_candados_en_entrega.py`.
_ADAPTER_RUTA = Path(__file__).resolve().parents[3].parent / "adapters" / "gate" / "python_unittest.py"
_ESP_ADAPTER = _ilu.spec_from_file_location("python_unittest_rojo_lista", _ADAPTER_RUTA)
adaptador_rojo = _ilu.module_from_spec(_ESP_ADAPTER)
_ESP_ADAPTER.loader.exec_module(adaptador_rojo)

BASE = "b" * 40
HEAD = "a" * 40
FASE_PY = "fase-py"
FASE_RS = "fase-rs"


def _exige_lista(test):
    """Rojo legítimo sin el fix: el runner debe unir `gate=[...]`/`junit=[...]`.

    Sin `_junits`/`_leer_junits` en scripts/gate/runner.py el `contrato.junit`
    de la base revienta con `TypeError: ... not list` (carga, no veredicto).
    Esta aserción nombra lo que falta y convierte ese error en fallo.
    """
    test.assertTrue(hasattr(gate, "_junits") and hasattr(gate, "_leer_junits"),
                    "falta soporte de gate=[...]/junit=[...] en scripts/gate/runner.py"
                    " (_junits/_leer_junits)")


def _junit(tests, fallidos=0, errores=0, nombres=()):
    """JUnit con `tests` casos; los primeros `fallidos+errores` llevan marca."""
    raiz = ET.Element("testsuite", tests=str(tests), failures=str(fallidos), errors=str(errores))
    nombres = list(nombres)
    for i in range(tests):
        caso = ET.SubElement(raiz, "testcase", name=(nombres[i] if i < len(nombres) else f"test_{i}"),
                             classname="fase")
        if i < fallidos:
            ET.SubElement(caso, "failure", message="boom")
        elif i < fallidos + errores:
            ET.SubElement(caso, "error", message="boom")
    return ET.tostring(raiz, encoding="unicode")




class RojoJunitListaTest(unittest.TestCase):
    """R4 (M-53): `rojo` con `junit = [...]` usa el JUnit de la fase Python.

    Sin el fix, `_rojo` pasaba la lista tal cual a `--junit` y
    `ElementTree.write` reventaba con `TypeError`: la corrida sobre la base
    no dejaba JUnit y `fallan_en_base` daba None (G-2544/G-2545, fail-closed).
    Unitario con dobles sobre el adapter en proceso: ni git ni subprocess.
    """

    def _rojo(self, junit_config):
        vistos = []
        with patch.object(adaptador_rojo, "_junit_de_config", return_value=junit_config), \
             patch.object(adaptador_rojo, "_correr",
                          side_effect=lambda argv: (vistos.append(argv), 0)[1]):
            codigo = adaptador_rojo._rojo(["scripts/tests/test_x.py"])
        return codigo, (vistos[0] if vistos else None)

    def test_rojo_con_junit_en_lista_usa_el_primero(self):
        codigo, argv = self._rojo(["reports/junit.xml", "reports/junit-rust.xml"])
        self.assertEqual(codigo, 0)
        self.assertEqual(argv[:3], ["--junit", "reports/junit.xml", "--"])
        self.assertIsInstance(argv[1], str)

    def test_rojo_con_junit_en_cadena_no_cambia(self):
        codigo, argv = self._rojo("reports/junit.xml")
        self.assertEqual(codigo, 0)
        self.assertEqual(argv[:3], ["--junit", "reports/junit.xml", "--"])

    def test_rojo_con_lista_vacia_es_error_config(self):
        with patch.object(adaptador_rojo, "_junit_de_config", return_value=[]), \
             patch.object(adaptador_rojo.sys.stderr, "write"):
            try:
                codigo = adaptador_rojo._rojo(["scripts/tests/test_x.py"])
            except TypeError as e:
                self.fail(f"sin soporte de junit-lista en _rojo (RUST-02): {e}")
            self.assertEqual(codigo, 2)


if __name__ == "__main__":
    unittest.main()
