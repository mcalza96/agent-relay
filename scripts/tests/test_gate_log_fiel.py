"""GATE-LOG-FIEL: el log del gate no repite ruido y no se pisa entre corridas.

Candados unitarios (adapter en proceso, sin subprocess; dobles en el gate):
- `correr` bufferiza por defecto: descarta lo que imprime un test que pasa y
  conserva lo que imprime el que falla junto a su traza; JUnit 2 / 1 fallo;
- lo mismo por `afectados` (`_correr(argv, suite=…)`), que no pasa banderas;
- con `-f`, una suite de dos tests rojos corre solo el primero;
- dos `gate()` sobre el mismo sha (rojo y después regate verde) dejan dos
  archivos: el de la fila roja sigue rojo y `fila["log"]` apunta a él.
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

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
sys.path.insert(0, str(SCRIPTS.parent / "adapters" / "gate"))
import python_unittest  # noqa: E402
from dw import fallos  # noqa: E402
from dw import gate as dw_gate  # noqa: E402

ADAPTER = SCRIPTS.parent / "adapters" / "gate" / "python_unittest.py"

FUENTE = """import unittest

class T(unittest.TestCase):
    def test_verde_ruidoso(self):
        print("RUIDO-DEL-VERDE")

    def test_rojo_con_senal(self):
        print("SENAL-DEL-ROJO")
        self.fail("boom-fiel")
"""

FUENTE_DOS_ROJOS = """import unittest

class T(unittest.TestCase):
    def test_rojo_a(self):
        self.fail("a-fiel")

    def test_rojo_b(self):
        self.fail("b-fiel")
"""

JUNIT_ROJA = ('<?xml version="1.0"?><testsuite tests="2" failures="1" errors="0" skipped="0">'
              '<testcase classname="test_log_fiel_buffer.T" name="test_verde_ruidoso" time="0.1"/>'
              '<testcase classname="test_log_fiel_buffer.T" name="test_rojo_con_senal" time="0.1">'
              '<failure message="boom-fiel">boom-fiel</failure></testcase></testsuite>')
SALIDA_ROJA = "..F.\nFAIL: test_rojo_con_senal\nRan 2 tests in 0.010s\n\nFAILED (failures=1)\n"
JUNIT_VERDE = ('<?xml version="1.0"?><testsuite tests="2" failures="0" errors="0" skipped="0">'
               '<testcase classname="test_log_fiel_buffer.T" name="test_verde_ruidoso" time="0.1"/>'
               '<testcase classname="test_log_fiel_buffer.T" name="test_rojo_con_senal" time="0.1"/>'
               '</testsuite>')
SALIDA_VERDE = "Ran 2 tests in 0.010s\n\nOK\n"


class LogFielAdapterTest(unittest.TestCase):
    def _raiz(self, nombre, fuente):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        raiz = Path(temporal.name)
        (raiz / f"{nombre}.py").write_text(fuente, encoding="utf-8")
        self.addCleanup(sys.modules.pop, nombre, None)
        return raiz

    def _correr(self, nombre, fuente, banderas=()):
        raiz = self._raiz(nombre, fuente)
        junit = raiz / "junit.xml"
        argv = [str(ADAPTER), "correr", "--junit", str(junit), "--", *banderas, nombre]
        salida = io.StringIO()
        with patch.object(sys, "argv", argv), \
             patch.object(python_unittest.os, "getcwd", return_value=str(raiz)), \
             contextlib.redirect_stdout(salida):
            codigo = python_unittest._main()
        return codigo, salida.getvalue(), junit

    def test_correr_bufferiza_y_deja_la_senal_del_rojo(self):
        codigo, salida, junit = self._correr("test_log_fiel_buffer", FUENTE)
        self.assertEqual(codigo, 1)
        self.assertNotIn("RUIDO-DEL-VERDE", salida)
        self.assertIn("SENAL-DEL-ROJO", salida)
        self.assertIn("boom-fiel", salida)
        self.assertIn("FAIL:", salida)
        resumen, aviso = fallos._leer_junit_xml(str(junit))
        self.assertIsNone(aviso, aviso)
        self.assertEqual(fallos.conteo(resumen),
                         {"corridos": 2, "fallidos": 1, "errores": 0, "saltados": 0})

    def test_afectados_bufferiza_la_suite_armada(self):
        nombre = "test_log_fiel_afectados"
        raiz = self._raiz(nombre, FUENTE)
        junit = raiz / "junit.xml"
        salida = io.StringIO()
        with patch.object(python_unittest.os, "getcwd", return_value=str(raiz)), \
             patch.object(sys, "path", [str(raiz), *sys.path]), \
             contextlib.redirect_stdout(salida):
            suite, banderas = python_unittest._suite([nombre])
            self.assertEqual(banderas, [])
            codigo = python_unittest._correr(["--junit", str(junit)], suite)
        self.assertEqual(codigo, 1)
        texto = salida.getvalue()
        self.assertNotIn("RUIDO-DEL-VERDE", texto)
        self.assertIn("SENAL-DEL-ROJO", texto)
        resumen, aviso = fallos._leer_junit_xml(str(junit))
        self.assertIsNone(aviso, aviso)
        self.assertEqual(fallos.conteo(resumen),
                         {"corridos": 2, "fallidos": 1, "errores": 0, "saltados": 0})

    def test_con_f_failfast_corta_la_suite_de_dos_rojos(self):
        codigo, salida, junit = self._correr(
            "test_log_fiel_failfast", FUENTE_DOS_ROJOS, banderas=("-f",))
        self.assertEqual(codigo, 1)
        self.assertIn("test_rojo_a", salida)
        self.assertNotIn("test_rojo_b", salida)
        resumen, aviso = fallos._leer_junit_xml(str(junit))
        self.assertIsNone(aviso, aviso)
        self.assertEqual(fallos.conteo(resumen),
                         {"corridos": 1, "fallidos": 1, "errores": 0, "saltados": 0})


class Reloj(datetime):
    """`now()` devuelve inicios controlados; `fromisoformat` sigue real para `_guardar_log`."""

    cola = None

    @classmethod
    def now(cls, tz=None):
        return cls.fromisoformat(next(cls.cola))


class LogFielCorridasTest(unittest.TestCase):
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
        Path(self.proyecto, ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s scripts/tests"\n'
            'junit = "reports/junit.xml"\n')
        self.comunes = base / "comunes"
        self.comunes.mkdir()
        self.filas = []

    def politica(self, xml, nombre):
        (self.scratch / "reports" / nombre).write_text(xml, encoding="utf-8")
        return fallos._leer_junit(str(self.scratch), f"reports/{nombre}", self.proyecto)

    def _git(self, *args):
        if args and args[-1].endswith("^{tree}"):
            return "ARBOL"
        if "--git-common-dir" in args:
            return str(self.comunes)
        raise AssertionError(f"git inesperado: {args}")

    def test_dos_gates_del_mismo_sha_no_se_pisan(self):
        # `datetime.now()` es ingenua: `astimezone()` solo le pone el huso, no corre la hora.
        Reloj.cola = iter(["2026-11-27T00:52:03", "2026-11-27T01:01:07"])
        roja = self.politica(JUNIT_ROJA, "roja.xml")
        verde = self.politica(JUNIT_VERDE, "verde.xml")
        parches = (
            patch.multiple(dw_gate, git=self._git, _commit=lambda *_: "TIP",
                           _carga_1m=lambda: 0.0,
                           _registrar_gate=lambda p, f: self.filas.append(f)),
            patch.object(dw_gate.sys, "stdout", new=io.StringIO()),
            patch.object(dw_gate, "datetime", Reloj),
            patch.object(dw_gate, "_verificar_gate",
                         side_effect=[(1, roja, SALIDA_ROJA), (0, verde, SALIDA_VERDE)]),
        )
        for parche in parches:
            parche.start()
        try:
            with self.assertRaises(ValueError):
                dw_gate.gate(self.proyecto, "MISMO-SHA", ticket="T-1", pr=7)
            self.assertEqual(dw_gate.gate(self.proyecto, "MISMO-SHA", ticket="T-1", pr=7,
                                         regate="verificar"), "TIP")
        finally:
            for parche in reversed(parches):
                parche.stop()

        roja_fila, verde_fila = self.filas
        logs = Path(self.gestion, ".sesiones", "gate-logs")
        esperada_roja = "TIP-20261127005203.log"
        esperada_verde = "TIP-20261127010107.log"
        self.assertEqual(sorted(p.name for p in logs.glob("*.log")),
                         sorted([esperada_roja, esperada_verde]))
        self.assertEqual(roja_fila["resultado"], "rojo")
        self.assertEqual(roja_fila["log"], str(logs / esperada_roja))
        self.assertIn("FAILED (failures=1)", (logs / esperada_roja).read_text(encoding="utf-8"))
        self.assertEqual(verde_fila["resultado"], "ok")
        self.assertNotIn("log", verde_fila)
        self.assertIn("OK", (logs / esperada_verde).read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
