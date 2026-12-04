"""GATE-FALLOS: un gate rojo dice qué test falló, según el JUnit.

El nombre del fallo sale del `testcase` con `<failure>` del JUnit; las
corridas anidadas en la salida ya no pueden contaminar el conteo ni el nombre.
"""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from datetime import datetime
from pathlib import Path
from unittest.mock import patch

from gate import runner as dw_gate  # noqa: E402
from gate import failures as fallos  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

FALLOS = "test_mod.TestCase > test_rompe"

# La principal (12 tests, 1 fallo) y una anidada que imprime su propio OK:
# el nombre y el conteo salen del JUnit, no de esta salida entretejida.
SALIDA_ANIDADA = (
    "..s.F.\n"
    "======================================================================\n"
    "FAIL: test_rompe (test_mod.TestCase)\n"
    "----------------------------------------------------------------------\n"
    "Ran 1 test in 0.001s\n\nOK\n"
    "----------------------------------------------------------------------\n"
    "Ran 12 tests in 3.210s\n\nFAILED (failures=1)\n"
)
SALIDA_VERDE = "..s.\n----------------------------------------------------------------------\nRan 12 tests in 3.210s\n\nOK\n"
SALIDA_TRONCADA = "Ran 12 tests in 3.210s\n\ncola del log sin nombre de test\n"


def junit(fallidos=1, tests=12, nombre="test_rompe"):
    caso = (f'<testcase classname="test_mod.TestCase" name="{nombre}" time="0.2">'
            '<failure message="boom">boom</failure></testcase>') if fallidos else \
           f'<testcase classname="test_mod.TestCase" name="{nombre}" time="0.2"/>'
    return ('<?xml version="1.0"?><testsuite '
            f'tests="{tests}" failures="{fallidos}" errors="0" skipped="0">{caso}</testsuite>')


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class GateFallosTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.base = Path(temporal.name)
        self.proyecto = str(self.base / "app")
        os.makedirs(self.proyecto)
        self.gestion = str(self.base / "gestion")
        os.makedirs(self.gestion)
        self.scratch = self.base / "temporal"
        self.scratch.mkdir()
        (self.scratch / "reports").mkdir()
        config_local(self.proyecto).write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s scripts/tests"\n'
            'junit = "reports/junit.xml"\n')
        self.comunes = self.base / "comunes"
        self.comunes.mkdir()
        self.filas = []
        self.politica(junit())

    def politica(self, xml):
        (self.scratch / "reports" / "junit.xml").write_text(xml, encoding="utf-8")
        return fallos._leer_junit(str(self.scratch), "reports/junit.xml", str(self.proyecto))

    def _git_doble(self, *args):
        if args and args[-1].endswith("^{tree}"):
            return "ARBOL"
        if "--git-common-dir" in args:
            return str(self.comunes)
        raise AssertionError(f"git inesperado: {args}")

    @contextlib.contextmanager
    def _dobles(self, salida, codigo, politica=None):
        with patch.multiple(dw_gate, git=self._git_doble, _commit=lambda *_: "TIP",
                            _carga_1m=lambda: 0.0,
                            _registrar_gate=lambda p, f: self.filas.append(f)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()), \
             patch.object(dw_gate, "_verificar_gate",
                          return_value=(codigo, politica or self.politica(junit()), salida)), \
             patch.object(dw_gate, "_correr_en_temporal", return_value=(codigo, salida, None)):
            yield

    def test_anidado_ok_entre_fail_y_ran_nombra_el_test(self):
        resumen, _ = self.politica(junit())
        self.assertEqual(resumen["nombres"], [FALLOS])

    def test_nido_rojo_antes_de_la_principal_no_contamina(self):
        resumen, _ = self.politica(junit(nombre="rompe"))
        self.assertEqual(resumen["nombres"], ["test_mod.TestCase > rompe"])

    def test_rojo_completo_deja_el_id_en_fallos(self):
        with self._dobles(SALIDA_ANIDADA, 1), self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7)
        self.assertEqual(self.filas[-1]["fallos"], [FALLOS])

    def test_rojo_incremental_deja_el_id_en_fallos(self):
        def corre(*_a, **_k):
            return 1, SALIDA_ANIDADA, self.politica(junit())
        with self._dobles(SALIDA_ANIDADA, 1), \
             patch.object(dw_gate, "_correr_en_temporal", side_effect=corre), \
             self.assertRaises(ValueError):
            dw_gate._gate_incremental(self.proyecto, "TIP", ["test_a"], "b" * 40, pr=9)
        self.assertEqual(self.filas[-1]["fallos"], [FALLOS])
        self.assertEqual(self.filas[-1]["etapa"], "incremental")

    def test_verde_deja_fallos_vacio(self):
        with self._dobles(SALIDA_VERDE, 0, self.politica(junit(fallidos=0))):
            self.assertEqual(dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7), "TIP")
        self.assertEqual(self.filas[-1]["fallos"], [])

    def test_rojo_sin_nombre_guarda_el_log_completo(self):
        with self._dobles(SALIDA_TRONCADA, 1, self.politica(junit(fallidos=0))), \
             self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7)
        fila = self.filas[-1]
        self.assertIsNone(fila["fallos"])
        ruta = Path(fila["log"])
        self.assertEqual(ruta.name, "TIP-" + datetime.fromisoformat(fila["inicio"]).strftime("%Y%m%d%H%M%S") + ".log")
        self.assertEqual(ruta.read_text(encoding="utf-8"), SALIDA_TRONCADA)


if __name__ == "__main__":
    unittest.main()
