"""ROJO-SIN-INIT: `__init__` es el paquete de la suite, no un módulo de test.

`python3 -m unittest __init__` falla siempre con
`ERROR __init__ (unittest.loader._FailedTest.__init__)` más un TypeError: la
corrida acotada de una PR que toca `scripts/tests/__init__.py` nunca corría.
El filtro vive en `_comando_incremental` (chokepoint), así lo heredan
`_gate_incremental` y `dw.rojo._argv_rojo` sin tocar ningún llamador.
"""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch


from core import receipt_contract as contrato  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from gate import red as comandos_rojo  # noqa: E402  CORTE-CAPAS-CORE: casa nueva

GATE = "python3 -m unittest discover -s scripts/tests"


class ComandoIncrementalTest(unittest.TestCase):
    def test_descarta_init_y_deja_solo_el_test(self):
        # Candado del ticket: con ["__init__", "test_x"] el argv tiene solo
        # test_x. El gate de descubrimiento es el real del repo.
        argv, dirdesc = dw_gate._comando_incremental(GATE, ["__init__", "test_x"])
        self.assertEqual(argv, ["python3", "-m", "unittest", "test_x"])
        self.assertEqual(dirdesc, "scripts/tests")

    def test_solo_init_devuelve_argv_sin_modulos(self):
        # Elegimos argv sin módulos antes que None: con None, `_argv_rojo`
        # caería en su fallback `python3 -m unittest <modulos>` y volvería a
        # introducir `__init__` (punteado). Así ningún llamador lo reintroduce.
        argv, dirdesc = dw_gate._comando_incremental(GATE, ["__init__"])
        self.assertEqual(argv, ["python3", "-m", "unittest"])
        self.assertEqual(dirdesc, "scripts/tests")
        self.assertNotIn("__init__", argv)

    def test_conserva_banderas_y_orden_de_los_tests(self):
        argv, _ = dw_gate._comando_incremental(
            "python3 -m unittest discover -q -s scripts/tests",
            ["__init__", "test_a", "test_b"])
        self.assertEqual(argv, ["python3", "-m", "unittest", "-q", "test_a", "test_b"])

    def test_modulo_invalido_sigue_sin_reescribirse(self):
        # El filtro no relaja la validación: un nombre no identificador sigue
        # cayendo a suite completa, con o sin `__init__` en la lista.
        self.assertIsNone(dw_gate._comando_incremental(GATE, ["__init__", "pkg.test_x"]))
        self.assertIsNone(dw_gate._comando_incremental(GATE, ["__init__", ""]))
        self.assertIsNone(dw_gate._comando_incremental(GATE, ["__init__", "con-guion"]))


class ArgvRojoTest(unittest.TestCase):
    def test_rojo_no_pasa_init_al_unittest(self):
        # ROJO-POR-CONTRATO: el comando lo arma el contrato; rojo.py no nombra
        # lenguaje. El filtro de `__init__` sigue en el chokepoint del gate.
        with patch("gestion.gate", return_value=GATE):
            comando, extra, corridos = comandos_rojo.comando_rojo(
                "proyecto", ["scripts/tests/__init__.py", "scripts/tests/test_x.py"])
        self.assertEqual(comando, "python3 -m unittest test_x")
        self.assertNotIn("__init__", comando)
        self.assertIn("scripts/tests", (extra or {}).get("PYTHONPATH", ""))

    def test_rojo_solo_init_no_pasa_init(self):
        with patch("gestion.gate", return_value=GATE):
            comando, extra, corridos = comandos_rojo.comando_rojo(
                "proyecto", ["scripts/tests/__init__.py"])
        self.assertEqual(comando, "python3 -m unittest")
        self.assertNotIn("__init__", comando)


if __name__ == "__main__":
    unittest.main()
