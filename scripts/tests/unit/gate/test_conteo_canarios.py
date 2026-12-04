"""CONTEO-CANARIOS: el conteo y los nombres salen del JUnit, no del log.

Candados (dobles, sin suite real):
- G-414: principal de 2225 tests con canarios anidados en la salida → rojo
  legible, con el conteo del JUnit y la salida completa en el log.
- un rojo real con fallos propios conserva su conteo y nombra solo sus fallos.
- dos suites empatadas en N con resumen distinto → se cuentan sus casos
  (VEREDICTO-UN-JUEZ: no hay ambigüedad en el JUnit).
"""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from gate import runner as dw_gate  # noqa: E402
from gate import failures as fallos  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

G414 = ("............\nRan 2225 tests in 281.128s\n\nOK (skipped=1)\n"
        "F\n======================================================================\n"
        "FAIL: test_existe (test_resultado.T)\n\n"
        "----------------------------------------------------------------------\n"
        "Ran 1 test in 0.001s\n\nFAILED (failures=1)\n")
ROJO_REAL = ("FF\nRan 12 tests in 1.0s\n\nFAILED (failures=2)\n")
EMPATE = ('<?xml version="1.0"?><testsuites>'
          '<testsuite tests="5" failures="0" errors="0"><testcase name="a"/></testsuite>'
          '<testsuite tests="5" failures="1" errors="0"><testcase name="b"><failure/></testcase></testsuite>'
          '</testsuites>')
# JUNIT-POR-ARCHIVO (M-4240): vitest emite una suite por archivo; empatan en N pero la raíz trae el total.
POR_ARCHIVO = ('<?xml version="1.0"?><testsuites tests="4" failures="1" errors="0">'
               '<testsuite tests="2" failures="0" errors="0"><testcase name="a"/><testcase name="b"/></testsuite>'
               '<testsuite tests="2" failures="1" errors="0"><testcase name="c"/>'
               '<testcase name="d"><failure/></testcase></testsuite></testsuites>')


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class ConteoCanariosTest(unittest.TestCase):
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

    def conjunto(self, xml, nombre="junit.xml"):
        (self.scratch / "reports" / nombre).write_text(xml, encoding="utf-8")
        return fallos._leer_junit(str(self.scratch), f"reports/{nombre}", str(self.proyecto))

    def junit(self, tests, fallidos=0, saltados=0, nombres=()):
        casos = "".join(f'<testcase classname="suite" name="{n}" time="0.1">'
                        '<failure message="x">boom</failure></testcase>' for n in nombres)
        return ('<?xml version="1.0"?><testsuite '
                f'tests="{tests}" failures="{fallidos}" errors="0" skipped="{saltados}">'
                f'{casos}</testsuite>')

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

    def _corre(self, salida, politica, codigo=1):
        with self._dobles(salida, codigo, politica), self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="C-1", pr=7)
        return self.filas[-1]

    def test_g414_rojo_legible_con_conteo_del_junit(self):
        politica = self.conjunto(self.junit(2225, saltados=1))
        fila = self._corre(G414, politica)
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["tests"], {"corridos": 2225, "fallidos": 0,
                                         "errores": 0, "saltados": 1})
        self.assertNotEqual(fila.get("motivo"), "conteo-ambiguo")
        self.assertIsNone(fila["fallos"])
        log = Path(fila["log"]).read_text(encoding="utf-8")
        self.assertIn("Ran 2225 tests", log)
        self.assertIn("FAILED (failures=1)", log)  # la causa ajena queda en el log, no en el motivo

    def test_rojo_real_cuenta_y_nombra_solo_sus_fallos(self):
        politica = self.conjunto(self.junit(12, 2, nombres=("test_uno", "test_dos")))
        fila = self._corre(ROJO_REAL, politica)
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["tests"], {"corridos": 12, "fallidos": 2,
                                         "errores": 0, "saltados": 0})
        self.assertEqual(fila["fallos"], ["suite > test_uno", "suite > test_dos"])

    def test_suites_por_archivo_que_cuadran_con_el_total_no_son_ambiguas(self):
        resumen, avisos = self.conjunto(POR_ARCHIVO, "por_archivo.xml")
        self.assertEqual((resumen["tests"], resumen["fallos"]), (4, 1))
        self.assertNotIn("conteo-ambiguo", avisos)

    def test_empate_de_n_con_resumen_distinto_cuenta_sus_casos(self):
        resumen, avisos = self.conjunto(EMPATE, "empate.xml")
        fila = self._corre(EMPATE, (resumen, avisos))
        self.assertEqual(fila["tests"], {"corridos": 2, "fallidos": 1, "errores": 0, "saltados": 0})
        self.assertEqual(fila["resultado"], "rojo")


if __name__ == "__main__":
    unittest.main()
