"""GATE-ROJO-CON-CAUSA: un rojo del gate siempre deja su causa legible.

Candados (dobles, sin suite real):
- dos suites empatadas en N con resumen distinto → se cuentan sus casos
  (VEREDICTO-UN-JUEZ: el JUnit no es ambiguo, cada testcase cuenta una vez);
- una principal verde con fallos anidados en la salida conserva su conteo;
- el rojo guarda la salida COMPLETA en gate-logs/<sha12>-<inicio>.log.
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
import gate.boundary as frontera  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

AMBIGUO = ('<?xml version="1.0"?><testsuites>'
           '<testsuite tests="5" failures="0" errors="0"><testcase name="a"/></testsuite>'
           '<testsuite tests="5" failures="1" errors="0"><testcase name="b"><failure/></testcase></testsuite>'
           '</testsuites>')
PRINCIPAL_OK = ('<?xml version="1.0"?><testsuite tests="1070" failures="0" errors="0" '
                'skipped="1"></testsuite>')
PRINCIPAL_ROJA = ('<?xml version="1.0"?><testsuite tests="12" failures="1" errors="0" skipped="0">'
                  '<testcase classname="test_mod.TestCase" name="rompe" time="0.2">'
                  '<failure message="boom">boom</failure></testcase></testsuite>')
FALLOS = ["test_mod.TestCase > rompe"]

SALIDA_OK_ANIDADA = ("FAIL: test_hijo (test_hijo.Test)\nRan 1070 tests in 188.9s\n\n"
                     "OK (skipped=1)\nRan 1 test in 0.000s\n\nFAILED (failures=1)\n")
SALIDA_ROJA = ("..s.F.\nFAIL: test_rompe (test_mod.TestCase)\n"
               "Ran 12 tests in 3.210s\n\nFAILED (failures=1)\n")


def nombre_log(fila):
    return datetime.fromisoformat(fila["inicio"]).strftime("%Y%m%d%H%M%S")


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class GateRojoConCausaTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.proyecto = str(base / "app")
        os.makedirs(self.proyecto)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        self.scratch = base / "temporal"
        (self.scratch / "reports").mkdir(parents=True)
        config_local(self.proyecto).write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s scripts/tests"\n'
            'junit = "reports/junit.xml"\n')
        self.comunes = base / "comunes"
        self.comunes.mkdir()
        self.filas = []

    def conjunto(self, xml, nombre):
        (self.scratch / "reports" / nombre).write_text(xml, encoding="utf-8")
        return frontera._leer_junit(str(self.scratch), f"reports/{nombre}", str(self.proyecto))

    def _git_doble(self, *args):
        if args and args[-1].endswith("^{tree}"):
            return "ARBOL"
        if "--git-common-dir" in args:
            return str(self.comunes)
        raise AssertionError(f"git inesperado: {args}")

    @contextlib.contextmanager
    def _dobles(self, salida, codigo, politica):
        with patch.multiple(dw_gate, git=self._git_doble, _commit=lambda *_: "TIP",
                            _carga_1m=lambda: 0.0,
                            _registrar_gate=lambda p, f: self.filas.append(f)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()), \
             patch.object(dw_gate, "_verificar_gate", return_value=(codigo, politica, salida)):
            yield

    def _corre_rojo(self, salida, xml, nombre="junit.xml"):
        with self._dobles(salida, 1, self.conjunto(xml, nombre)), self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7)
        return self.filas[-1]

    def test_suites_empatadas_cuentan_sus_casos(self):
        resumen, _ = self.conjunto(AMBIGUO, "amb.xml")
        self.assertEqual(frontera.conteo(resumen), {"corridos": 2, "fallidos": 1,
                                                 "errores": 0, "saltados": 0})

    def test_doble_ambiguo_deja_motivo_y_log_en_fila(self):
        fila = self._corre_rojo("Ran 5 tests in 0.1s\n\nOK\nRan 5 tests in 0.2s\n\nFAILED (failures=1)\n",
                                AMBIGUO, "amb.xml")
        self.assertEqual(fila["tests"], {"corridos": 2, "fallidos": 1, "errores": 0, "saltados": 0})
        self.assertEqual(fila["fallos"], ["b"])  # el rojo nombra su fallo
        ruta = Path(fila["log"])
        self.assertEqual(ruta.name, f"TIP-{nombre_log(fila)}.log")
        self.assertIn("Ran 5 tests", ruta.read_text(encoding="utf-8"))

    def test_principal_ok_no_nombra_fallos_anidados(self):
        resumen, _ = self.conjunto(PRINCIPAL_OK, "ok.xml")
        self.assertEqual(frontera.conteo(resumen), {"corridos": 1070, "fallidos": 0,
                                                 "errores": 0, "saltados": 1})
        self.assertIsNone(frontera._fallos(resumen))

    def test_cero_cero_con_failed_no_finge_verde(self):
        fila = self._corre_rojo(SALIDA_OK_ANIDADA, PRINCIPAL_OK, "ok.xml")
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["tests"], {"corridos": 1070, "fallidos": 0,
                                          "errores": 0, "saltados": 1})
        self.assertNotEqual(fila.get("motivo"), "conteo-ambiguo")
        self.assertIn("FAILED (failures=1)", Path(fila["log"]).read_text(encoding="utf-8"))
        self.assertIsNone(fila["fallos"])
        self.assertIn("Ran 1070 tests", Path(fila["log"]).read_text(encoding="utf-8"))

    def test_principal_roja_nombra_y_cuenta(self):
        resumen, _ = self.conjunto(PRINCIPAL_ROJA, "roja.xml")
        self.assertEqual(frontera.conteo(resumen), {"corridos": 12, "fallidos": 1,
                                                 "errores": 0, "saltados": 0})
        self.assertEqual(frontera._fallos(resumen), FALLOS)

    def test_rojo_guarda_log_completo_con_ran_principal(self):
        cuerpo = "".join(f"linea {i} de relleno para pasar las 200\n" for i in range(300))
        salida = "Ran 12 tests in 3.210s\n\n" + cuerpo + "FAILED (failures=1)\n"
        fila = self._corre_rojo(salida, PRINCIPAL_ROJA, "roja.xml")
        ruta = Path(fila["log"])
        self.assertEqual(ruta.name, f"TIP-{nombre_log(fila)}.log")
        texto = ruta.read_text(encoding="utf-8")
        self.assertEqual(texto, salida)
        self.assertGreater(len(texto.splitlines()), 200)
        self.assertIn("Ran 12 tests", texto)
        self.assertNotIn("fallos_log", fila)

    def test_verde_no_guarda_log_ni_motivo(self):
        politica = self.conjunto(PRINCIPAL_OK, "ok.xml")
        with self._dobles("Ran 12 tests in 3.210s\n\nOK\n", 0, politica):
            self.assertEqual(dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7), "TIP")
        fila = self.filas[-1]
        self.assertNotIn("log", fila)
        self.assertNotIn("motivo", fila)


if __name__ == "__main__":
    unittest.main()
