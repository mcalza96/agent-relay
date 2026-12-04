"""GATE-LOG-FIEL: el log del gate descarta ruido y no se pisa entre corridas.

Candados unitarios (adapter en proceso, sin subprocess; gate con dobles):
- `correr` bufferiza por defecto: calla al test verde que imprime y conserva la
  señal del rojo junto a su traza; el JUnit cuenta 2 tests y 1 fallo;
- lo mismo por `afectados`, que arma la suite y la pasa a `_correr` sin banderas;
- con `-f`, de dos tests rojos corre solo el primero;
- dos `gate()` sobre el mismo sha dejan dos logs; el de la fila roja conserva
  su contenido rojo y `fila["log"]` apunta a él.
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

RAIZ = Path(__file__).resolve().parents[3]
import python_unittest as adaptador  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
import gate.boundary as frontera  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

ADAPTER = RAIZ.parent / "adapters" / "gate" / "python_unittest.py"

FUENTE_MEZCLADA = """import unittest

class PruebaFiel(unittest.TestCase):
    def test_verde_con_ruido(self):
        print("RUIDO-VERDE")

    def test_rojo_con_senal(self):
        print("SENAL-ROJA")
        self.fail("boom-fiel")
"""

FUENTE_DOS_ROJOS = """import unittest

class PruebaFiel(unittest.TestCase):
    def test_rojo_primero(self):
        self.fail("a-fiel")

    def test_rojo_segundo(self):
        self.fail("b-fiel")
"""

JUNIT_ROJA = ('<?xml version="1.0"?><testsuite tests="2" failures="1" errors="0" skipped="0">'
              '<testcase classname="fiel.PruebaFiel" name="test_verde_con_ruido" time="0.1"/>'
              '<testcase classname="fiel.PruebaFiel" name="test_rojo_con_senal" time="0.1">'
              '<failure message="boom-fiel">boom-fiel</failure></testcase></testsuite>')
SALIDA_ROJA = "..F.\nFAIL: test_rojo_con_senal\nRan 2 tests in 0.010s\n\nFAILED (failures=1)\n"
JUNIT_VERDE = ('<?xml version="1.0"?><testsuite tests="2" failures="0" errors="0" skipped="0">'
               '<testcase classname="fiel.PruebaFiel" name="test_verde_con_ruido" time="0.1"/>'
               '<testcase classname="fiel.PruebaFiel" name="test_rojo_con_senal" time="0.1"/>'
               '</testsuite>')
SALIDA_VERDE = "Ran 2 tests in 0.010s\n\nOK\n"
CONTEO_MEZCLADO = {"corridos": 2, "fallidos": 1, "errores": 0, "saltados": 0}
CONTEO_UN_ROJO = {"corridos": 1, "fallidos": 1, "errores": 0, "saltados": 0}


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class AdapterFielTest(unittest.TestCase):
    def _modulo(self, nombre, fuente):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        raiz = Path(temporal.name)
        (raiz / f"{nombre}.py").write_text(fuente, encoding="utf-8")
        self.addCleanup(sys.modules.pop, nombre, None)
        return raiz

    def _correr(self, nombre, fuente, banderas=()):
        raiz = self._modulo(nombre, fuente)
        junit = raiz / "junit.xml"
        argv = [str(ADAPTER), "correr", "--junit", str(junit), "--", *banderas, nombre]
        salida = io.StringIO()
        with patch.object(sys, "argv", argv), \
             patch.object(adaptador.os, "getcwd", return_value=str(raiz)), \
             contextlib.redirect_stdout(salida):
            codigo = adaptador._main()
        return codigo, salida.getvalue(), junit

    def test_correr_bufferiza_y_deja_la_senal_del_rojo(self):
        codigo, texto, junit = self._correr("fiel_buffer", FUENTE_MEZCLADA)
        self.assertEqual(codigo, 1)
        self.assertNotIn("RUIDO-VERDE", texto)
        self.assertIn("SENAL-ROJA", texto)
        self.assertIn("boom-fiel", texto)
        self.assertIn("FAIL:", texto)
        resumen, aviso = frontera._leer_junit_xml(str(junit))
        self.assertIsNone(aviso, aviso)
        self.assertEqual(frontera.conteo(resumen), CONTEO_MEZCLADO)

    def test_afectados_bufferiza_la_suite_armada(self):
        nombre = "fiel_afectados"
        raiz = self._modulo(nombre, FUENTE_MEZCLADA)
        junit = raiz / "junit.xml"
        salida = io.StringIO()
        with patch.object(adaptador.os, "getcwd", return_value=str(raiz)), \
             patch.object(sys, "path", [str(raiz), *sys.path]), \
             contextlib.redirect_stdout(salida):
            suite, banderas = adaptador._suite([nombre])
            self.assertEqual(banderas, [])
            codigo = adaptador._correr(["--junit", str(junit)], suite)
        self.assertEqual(codigo, 1)
        texto = salida.getvalue()
        self.assertNotIn("RUIDO-VERDE", texto)
        self.assertIn("SENAL-ROJA", texto)
        resumen, aviso = frontera._leer_junit_xml(str(junit))
        self.assertIsNone(aviso, aviso)
        self.assertEqual(frontera.conteo(resumen), CONTEO_MEZCLADO)

    def test_con_f_failfast_corta_la_suite_de_dos_rojos(self):
        codigo, texto, junit = self._correr("fiel_failfast", FUENTE_DOS_ROJOS, banderas=("-f",))
        self.assertEqual(codigo, 1)
        self.assertIn("test_rojo_primero", texto)
        self.assertNotIn("test_rojo_segundo", texto)
        resumen, aviso = frontera._leer_junit_xml(str(junit))
        self.assertIsNone(aviso, aviso)
        self.assertEqual(frontera.conteo(resumen), CONTEO_UN_ROJO)


class Reloj(datetime):
    """`now()` entrega inicios controlados; `fromisoformat` sigue real para `_guardar_log`."""

    cola = None

    @classmethod
    def now(cls, tz=None):
        return cls.fromisoformat(next(cls.cola))


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class CorridasFielTest(unittest.TestCase):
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

    def _politica(self, xml, nombre):
        (self.scratch / "reports" / nombre).write_text(xml, encoding="utf-8")
        return frontera._leer_junit(str(self.scratch), f"reports/{nombre}", self.proyecto)

    def _git(self, *args):
        if args and args[-1].endswith("^{tree}"):
            return "ARBOL"
        if "--git-common-dir" in args:
            return str(self.comunes)
        raise AssertionError(f"git inesperado: {args}")

    def test_dos_gates_del_mismo_sha_no_se_pisan(self):
        # `now()` es ingenua: `astimezone()` solo pone el huso, no corre la hora.
        Reloj.cola = iter(["2026-11-27T00:52:03", "2026-11-27T01:01:07"])
        roja = self._politica(JUNIT_ROJA, "roja.xml")
        verde = self._politica(JUNIT_VERDE, "verde.xml")
        parches = (
            patch.multiple(dw_gate, git=self._git, _commit=lambda *_: "TIP",
                           _carga_1m=lambda: 0.0,
                           _registrar_gate=lambda proyecto, fila: self.filas.append(fila)),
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
        esperada_roja, esperada_verde = "TIP-20261127005203.log", "TIP-20261127010107.log"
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
