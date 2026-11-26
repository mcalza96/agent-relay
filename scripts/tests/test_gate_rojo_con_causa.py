"""GATE-ROJO-CON-CAUSA: un rojo del gate siempre deja su causa legible.

Candados (dobles, sin suite real):
- rojo-sin-fix: con una salida doble que intercala una anidada `OK` después
  de la principal `FAILED (failures=1)`, el conteo actual da 0 fallidos; con
  el fix da 1 o `conteo-ambiguo` (esta doble da ambiguo: tests null + motivo).
- un rojo deja un log con la línea `Ran N` de la principal (doble de proceso).
"""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate as dw_gate  # noqa: E402

FALLOS = "FAIL: test_rompe (test_mod.TestCase)"

# Doble del candado: la anidada (Ran 1 + OK) se intercala entre la Ran 5
# principal y su FAILED. Sin el fix el conteo da 0 fallidos (toma el OK
# anidado); con el fix no hay conteo (el resumen no es del mismo flujo).
DOBLE_AMBIGUA = (
    "..F.\n"
    "======================================================================\n"
    f"{FALLOS}\n"
    "----------------------------------------------------------------------\n"
    "Traceback (most recent call last):\n"
    '  File "test_mod.py", line 9, in test_rompe\n'
    "    self.assertEqual(1, 2)\n"
    "AssertionError: 1 != 2\n"
    "\n"
    "----------------------------------------------------------------------\n"
    "Ran 5 tests in 3.210s\n"
    "\n"
    "Ran 1 test in 0.001s\n"
    "\n"
    "OK\n"
    "----------------------------------------------------------------------\n"
    "FAILED (failures=1)\n"
)

# Principal verde primero y anidadas después: el conteo sigue siendo el de la
# principal (no todo lo múltiple es ambiguo).
DOBLE_PRINCIPAL_OK = (
    "FAIL: test_hijo (test_hijo.Test)\n"
    "Traceback (most recent call last):\n"
    '  File "x", line 1, in test_hijo\n'
    "AssertionError: 3 != 4\n"
    "\n"
    "----------------------------------------------------------------------\n"
    "Ran 1070 tests in 188.9s\n"
    "\n"
    "OK (skipped=1)\n"
    "Ran 1 test in 0.000s\n"
    "FAILED (failures=1)\n"
    "Ran 1 test in 0.000s\n"
    "OK\n"
)

# Principal roja clásica con anidada entremedio (ancla de regresión).
DOBLE_PRINCIPAL_ROJA = (
    "..s.F.\n"
    "======================================================================\n"
    f"{FALLOS}\n"
    "----------------------------------------------------------------------\n"
    "Traceback (most recent call last):\n"
    '  File "test_mod.py", line 9, in test_rompe\n'
    "    self.assertEqual(1, 2)\n"
    "AssertionError: 1 != 2\n"
    "\n"
    "----------------------------------------------------------------------\n"
    "Ran 1 test in 0.001s\n"
    "\n"
    "OK\n"
    "----------------------------------------------------------------------\n"
    "Ran 12 tests in 3.210s\n"
    "\n"
    "FAILED (failures=1)\n"
)


class GateRojoConCausaTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.base = Path(temporal.name)
        self.proyecto = str(self.base / "app")
        os.makedirs(self.proyecto)
        self.gestion = str(self.base / "gestion")
        os.makedirs(self.gestion)
        Path(self.proyecto, ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n')
        self.comunes = self.base / "comunes"
        self.comunes.mkdir()
        self.filas = []

    def _git_doble(self, *args):
        if args and args[-1].endswith("^{tree}"):
            return "ARBOL"
        if "--git-common-dir" in args:
            return str(self.comunes)
        raise AssertionError(f"git inesperado: {args}")

    @contextlib.contextmanager
    def _dobles(self, salida, codigo):
        with patch.multiple(dw_gate, git=self._git_doble, _commit=lambda *_: "TIP",
                            _carga_1m=lambda: 0.0,
                            _registrar_gate=lambda p, f: self.filas.append(f)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()), \
             patch.object(dw_gate, "_verificar_gate", return_value=(codigo, None, salida)):
            yield

    def _corre_rojo(self, salida):
        with self._dobles(salida, 1), self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7)
        return self.filas[-1]

    # Candado rojo-sin-fix: la doble ambigua no finge un 0/0 verde.
    def test_doble_ambiguo_no_da_conteo(self):
        self.assertIsNone(dw_gate._conteo_unittest(DOBLE_AMBIGUA))

    def test_doble_ambiguo_deja_motivo_y_log_en_fila(self):
        fila = self._corre_rojo(DOBLE_AMBIGUA)
        self.assertIsNone(fila["tests"])
        self.assertEqual(fila["motivo"], "conteo-ambiguo")
        self.assertEqual(fila["fallos"], [FALLOS])
        ruta = Path(fila["log"])
        self.assertEqual(ruta.name, "TIP.log")
        self.assertIn("Ran 5 tests", ruta.read_text(encoding="utf-8"))

    # No todo lo múltiple es ambiguo: principal OK adyacente se lee.
    def test_principal_ok_adyacente_se_lee(self):
        self.assertEqual(dw_gate._conteo_unittest(DOBLE_PRINCIPAL_OK),
                         {"corridos": 1070, "fallidos": 0, "errores": 0, "saltados": 1})

    def test_principal_ok_no_nombra_fallos_anidados(self):
        self.assertIsNone(dw_gate._fallos_unittest(DOBLE_PRINCIPAL_OK))

    def test_cero_cero_con_failed_no_finge_verde(self):
        fila = self._corre_rojo(DOBLE_PRINCIPAL_OK)
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["tests"], {"corridos": 1070, "fallidos": 0,
                                         "errores": 0, "saltados": 1})
        self.assertNotEqual(fila.get("motivo"), "conteo-ambiguo")
        self.assertIn("FAILED (failures=1)", fila["motivo"])
        self.assertIsNone(fila["fallos"])
        self.assertIn("Ran 1070 tests", Path(fila["log"]).read_text(encoding="utf-8"))

    def test_principal_roja_nombra_y_cuenta(self):
        self.assertEqual(dw_gate._conteo_unittest(DOBLE_PRINCIPAL_ROJA),
                         {"corridos": 12, "fallidos": 1, "errores": 0, "saltados": 0})
        self.assertEqual(dw_gate._fallos_unittest(DOBLE_PRINCIPAL_ROJA), [FALLOS])

    # Candado del log: el rojo guarda la salida COMPLETA (nada de tail) en
    # gate-logs/<sha12>.log y la fila cita esa ruta en `log`.
    def test_rojo_guarda_log_completo_con_ran_principal(self):
        cuerpo = "".join(f"linea {i} de relleno para pasar las 200\n" for i in range(300))
        salida = "Ran 12 tests in 3.210s\n\n" + cuerpo + "FAILED (failures=1)\n"
        fila = self._corre_rojo(salida)
        ruta = Path(fila["log"])
        self.assertEqual(ruta.name, "TIP.log")
        texto = ruta.read_text(encoding="utf-8")
        self.assertEqual(texto, salida)
        self.assertGreater(len(texto.splitlines()), 200)
        self.assertIn("Ran 12 tests", texto)
        self.assertNotIn("fallos_log", fila)

    def test_verde_no_guarda_log_ni_motivo(self):
        salida = "Ran 12 tests in 3.210s\n\nOK\n"
        with self._dobles(salida, 0):
            self.assertEqual(dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7), "TIP")
        fila = self.filas[-1]
        self.assertNotIn("log", fila)
        self.assertNotIn("motivo", fila)


if __name__ == "__main__":
    unittest.main()
