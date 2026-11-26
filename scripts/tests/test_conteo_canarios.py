"""CONTEO-CANARIOS: el par «Ran N» + resumen con el N mayor manda.

Candados (dobles, sin suite real):
- G-414: principal OK (2225) seguida de canarios FAILED → rojo legible, con el
  conteo de la principal y un motivo que nombra el resumen ajeno, no ambiguo.
- un rojo real con FAILED propio conserva su conteo y nombra solo sus fallos.
- dos pares empatados en N con resumen distinto siguen siendo ambiguos.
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

# Recorte de G-414 (.sesiones/gate-logs/4fed1ebd0e75.log): la suite real cierra
# en «Ran 2225 tests / OK (skipped=1)» y después vienen los canarios anidados.
G414 = (
    "............\n"
    "----------------------------------------------------------------------\n"
    "Ran 2225 tests in 281.128s\n"
    "\n"
    "OK (skipped=1)\n"
    "F\n"
    "======================================================================\n"
    "FAIL: test_existe (test_resultado.T)\n"
    "----------------------------------------------------------------------\n"
    "AssertionError: 1 != 2\n"
    "\n"
    "----------------------------------------------------------------------\n"
    "Ran 1 test in 0.001s\n"
    "\n"
    "FAILED (failures=1)\n"
)

ROJO_REAL = (
    "FF\n"
    "======================================================================\n"
    "FAIL: test_uno (test_suite.T)\n"
    "----------------------------------------------------------------------\n"
    "AssertionError: 1 != 2\n"
    "\n"
    "======================================================================\n"
    "FAIL: test_dos (test_suite.T)\n"
    "----------------------------------------------------------------------\n"
    "AssertionError: 3 != 4\n"
    "\n"
    "----------------------------------------------------------------------\n"
    "Ran 12 tests in 1.0s\n"
    "\n"
    "FAILED (failures=2)\n"
)

EMPATE_N = (
    "Ran 5 tests in 0.1s\n\nOK\n"
    "Ran 5 tests in 0.2s\n\nFAILED (failures=1)\n"
)


class ConteoCanariosTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.proyecto = str(base / "app")
        os.makedirs(self.proyecto)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        Path(self.proyecto, ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n')
        self.comunes = base / "comunes"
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

    def _corre(self, salida, codigo=1):
        with self._dobles(salida, codigo), self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="C-1", pr=7)
        return self.filas[-1]

    def test_g414_rojo_legible_con_conteo_y_causa(self):
        fila = self._corre(G414)
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["tests"], {"corridos": 2225, "fallidos": 0,
                                         "errores": 0, "saltados": 1})
        self.assertNotEqual(fila.get("motivo"), "conteo-ambiguo")
        self.assertIn("FAILED (failures=1)", fila["motivo"])
        self.assertIsNone(fila["fallos"])
        self.assertIn("Ran 2225 tests", Path(fila["log"]).read_text(encoding="utf-8"))

    def test_rojo_real_cuenta_y_nombra_solo_sus_fallos(self):
        fila = self._corre(ROJO_REAL)
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["tests"], {"corridos": 12, "fallidos": 2,
                                         "errores": 0, "saltados": 0})
        self.assertEqual(fila["fallos"], ["FAIL: test_uno (test_suite.T)",
                                          "FAIL: test_dos (test_suite.T)"])

    def test_empate_de_n_con_resumen_distinto_es_ambiguo(self):
        self.assertIsNone(dw_gate._conteo_unittest(EMPATE_N))
        fila = self._corre(EMPATE_N)
        self.assertIsNone(fila["tests"])
        self.assertEqual(fila["motivo"], "conteo-ambiguo")


if __name__ == "__main__":
    unittest.main()
