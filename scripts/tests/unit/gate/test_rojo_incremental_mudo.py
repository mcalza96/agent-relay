"""ROJO-INCREMENTAL-MUDO: el rojo de la entrega nombra el test que falló.

Los nombres y el conteo salen del JUnit (lector único), no del texto del log:
el detalle del rechazo nombra hasta 3 fallos y toda corrida deja su log.
"""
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

FALLOS = ["test_a.A > test_uno", "test_a.A > test_dos", "test_a.A > test_tres"]
SALIDA_ROJA = ("..F.FE.\nFAIL: test_uno (test_a.A.test_uno)\nFAIL: test_dos (test_a.A.test_dos)\nERROR: test_tres (test_a.A.test_tres)\nRan 2079 tests in 3.210s\n\nFAILED (failures=2, errors=1)\n")
SALIDA_VERDE = "Ran 2079 tests in 3.210s\n\nOK\n"
CONTEO_ROJO = {"corridos": 2079, "fallidos": 2, "errores": 1, "saltados": 0}
CONTEO_VERDE = {"corridos": 2079, "fallidos": 0, "errores": 0, "saltados": 0}


def junit(rojo=True, cuatro=False):
    if not rojo:
        return ('<?xml version="1.0"?><testsuite tests="2079" failures="0" errors="0" '
                'skipped="0"></testsuite>')
    nombres = ["test_uno", "test_dos", "test_tres"] + (["test_cuatro"] if cuatro else [])
    casos = "".join(
        f'<testcase classname="test_a.A" name="{n}" time="0.2">'
        + ('<error message="boom">boom</error>' if n == "test_tres" else
           '<failure message="boom">boom</failure>') + '</testcase>' for n in nombres)
    return ('<?xml version="1.0"?><testsuite tests="2079" failures="3" errors="1" skipped="0">'
            f'{casos}</testsuite>')


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class RojoIncrementalMudoTest(unittest.TestCase):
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
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.filas = []

    def politica(self, xml):
        (self.scratch / "reports" / "junit.xml").write_text(xml, encoding="utf-8")
        return frontera._leer_junit(str(self.scratch), "reports/junit.xml", str(self.proyecto))

    def _git(self, proyecto, *args):
        a = list(args)
        if a[0] == "rev-parse" and a[1].endswith("^{tree}"):
            return "ARBOL"
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return str(self.gitdir)
        if a[:3] == ["ls-tree", "-r", "--name-only"]:
            return "scripts/tests/test_otro.py\n"
        raise AssertionError(f"git inesperado: {a!r}")

    def _parches(self, salida, codigo, incremental, xml):
        politica = self.politica(xml)

        def corre(*_a, **_k):
            return codigo, salida, politica

        return (
            patch.object(dw_gate, "git", side_effect=self._git),
            patch.object(dw_gate, "_commit", side_effect=lambda p, s: s),
            patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: self.filas.append(f)),
            patch.object(dw_gate, "_verificar_gate", return_value=(codigo, politica, salida)),
            patch.object(dw_gate, "_correr_en_temporal", side_effect=corre if incremental else None),
            patch.object(dw_gate.sys, "stdout", new=io.StringIO()),
        )

    def _correr(self, salida, codigo, incremental, xml=None):
        parches = self._parches(salida, codigo, incremental, xml or junit(codigo != 0))
        for parche in parches:
            parche.start()
        try:
            if incremental:
                return dw_gate._gate_incremental(self.proyecto, "TIP", ["test_a"], "b" * 40, pr=9)
            return dw_gate.gate(self.proyecto, "TIP", ticket="T-1", pr=7)
        finally:
            for parche in reversed(parches):
                parche.stop()

    def _ruta_log(self, fila):
        inicio = datetime.fromisoformat(fila["inicio"]).strftime("%Y%m%d%H%M%S")
        return Path(self.gestion, ".sesiones", "gate-logs", f"TIP-{inicio}.log")

    def test_detalle_del_rechazo_incremental_nombra_los_tests(self):
        with self.assertRaises(ValueError) as ctx:
            self._correr(SALIDA_ROJA, 1, incremental=True)
        detalle = str(ctx.exception)
        self.assertIn("gate incremental rechazado", detalle)
        for id_fallo in FALLOS:
            self.assertIn(id_fallo, detalle)

    def test_detalle_del_rechazo_completo_nombra_los_tests(self):
        with self.assertRaises(ValueError) as ctx:
            self._correr(SALIDA_ROJA, 1, incremental=False)
        self.assertIn("gate rechazado", str(ctx.exception))
        for id_fallo in FALLOS:
            self.assertIn(id_fallo, str(ctx.exception))

    def test_detalle_nombra_hasta_tres_tests(self):
        with self.assertRaises(ValueError) as ctx:
            self._correr(SALIDA_ROJA, 1, incremental=True, xml=junit(cuatro=True))
        detalle = str(ctx.exception)
        for id_fallo in FALLOS:
            self.assertIn(id_fallo, detalle)
        self.assertNotIn("test_cuatro", detalle)

    def test_rojo_incremental_deja_fallos_tests_y_log(self):
        with self.assertRaises(ValueError):
            self._correr(SALIDA_ROJA, 1, incremental=True)
        fila = self.filas[-1]
        self.assertEqual(fila["fallos"], FALLOS)
        self.assertEqual(fila["tests"], CONTEO_ROJO)
        self.assertEqual(fila["modo"], "incremental")
        texto = self._ruta_log(fila).read_text(encoding="utf-8")
        for linea in ("FAIL: test_uno", "FAIL: test_dos", "ERROR: test_tres"):
            self.assertIn(linea, texto)
        self.assertIn("Ran 2079 tests", texto)
        self.assertEqual(fila["log"], str(self._ruta_log(fila)))

    def test_corrida_verde_completa_deja_log(self):
        self._correr(SALIDA_VERDE, 0, incremental=False)
        fila = self.filas[-1]
        self.assertEqual(fila["tests"], CONTEO_VERDE)
        self.assertNotIn("log", fila)
        self.assertEqual(self._ruta_log(fila).read_text(encoding="utf-8"), SALIDA_VERDE)

    def test_corrida_verde_incremental_deja_log(self):
        self.assertEqual(self._correr(SALIDA_VERDE, 0, incremental=True), "TIP")
        fila = self.filas[-1]
        self.assertEqual(fila["resultado"], "ok-incremental")
        self.assertEqual(fila["tests"], CONTEO_VERDE)
        self.assertNotIn("log", fila)
        self.assertEqual(self._ruta_log(fila).read_text(encoding="utf-8"), SALIDA_VERDE)

    def test_conteo_viene_del_junit_no_de_la_subcorrida(self):
        intercalada = ("Ran 429 tests in 1.000s\n\nFAILED (failures=3)\n"
                       "Ran 2079 tests in 300.0s\n\nOK\n")
        resumen, _ = self.politica(junit(rojo=False))
        self.assertEqual(frontera.conteo(resumen), CONTEO_VERDE)
        self._correr(intercalada, 0, incremental=False, xml=junit(rojo=False))
        fila = self.filas[-1]
        self.assertEqual(fila["tests"], CONTEO_VERDE)
        self.assertEqual(self._ruta_log(fila).read_text(encoding="utf-8"), intercalada)


if __name__ == "__main__":
    unittest.main()
