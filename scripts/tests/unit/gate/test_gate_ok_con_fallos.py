#!/usr/bin/env python3
"""GATE-OK-CON-FALLOS: un `ok` con fallos en el JUnit nunca queda ok.

Candados unitarios con dobles (ni suite real, ni git real, ni gestión real):
- el veredicto, completo e incremental, es rojo si el código es distinto de 0
  **o** si el conteo del JUnit trae fallidos/errores, aunque el código sea 0;
- los `FAILED` de corridas anidadas en la salida no cuentan: manda el JUnit;
- el lector único lee el conteo de la principal del log de la PR 364
  (2164/18/9) y el de una principal verde con `FAILED` anidados.
"""
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from gate import runner as dw_gate  # noqa: E402
import gate.boundary as frontera  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

# Corresponde al extracto literal del log de la PR 364 (2164/18/9, skipped=1).
JUNIT_PR364 = ('<?xml version="1.0"?><testsuite tests="2164" failures="18" errors="9" '
               'skipped="1"></testsuite>')
CONTEO_PR364 = {"corridos": 2164, "fallidos": 18, "errores": 9, "saltados": 1}

JUNIT_FALSA = ('<?xml version="1.0"?><testsuite tests="10" failures="1" errors="0" skipped="0">'
               '<testcase classname="a" name="falla" time="0.1">'
               '<failure message="x">boom</failure></testcase></testsuite>')
CONTEO_FALSA = {"corridos": 10, "fallidos": 1, "errores": 0, "saltados": 0}

JUNIT_ERROR = ('<?xml version="1.0"?><testsuite tests="10" failures="0" errors="1" skipped="0">'
               '<testcase classname="a" name="falla" time="0.1">'
               '<error message="x">boom</error></testcase></testsuite>')

# Principal verde en el JUnit; los únicos FAILED están en la salida anidada.
JUNIT_ANIDADA = ('<?xml version="1.0"?><testsuite tests="2164" failures="0" errors="0" '
                 'skipped="1"></testsuite>')
CONTEO_VERDE = {"corridos": 2164, "fallidos": 0, "errores": 0, "saltados": 1}
SALIDA_ANIDADA = ("Ran 2164 tests in 277.855s\n\nOK (skipped=1)\n"
                  "Ran 1 test in 0.000s\n\nFAILED (failures=1)\n"
                  "Ran 1 test in 0.001s\n\nOK\n")


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class GateOkConFallosTest(unittest.TestCase):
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
            return "ARBOL-" + a[1].split("^")[0]
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return str(self.gitdir)
        if a[:3] == ["ls-tree", "-r", "--name-only"]:
            return "scripts/tests/test_otro.py\n"
        raise AssertionError(f"git inesperado: {a!r}")

    def _correr(self, xml, codigo, incremental, salida="", sha="TIP"):
        politica = self.politica(xml)

        def corre(*_a, **_k):
            return codigo, salida, politica

        parches = (
            patch.object(dw_gate, "git", side_effect=self._git),
            patch.object(dw_gate, "_commit", side_effect=lambda p, s: s),
            patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: self.filas.append(f)),
            patch.object(dw_gate, "_verificar_gate", return_value=(codigo, politica, salida)),
            patch.object(dw_gate, "_correr_en_temporal", side_effect=corre if incremental else None),
            patch.object(dw_gate.sys, "stdout", new=io.StringIO()),
        )
        for parche in parches:
            parche.start()
        try:
            if incremental:
                return dw_gate._gate_incremental(self.proyecto, sha, ["test_a"], "b" * 40, pr=9)
            return dw_gate.gate(self.proyecto, sha, ticket="T-1", pr=7)
        finally:
            for parche in reversed(parches):
                parche.stop()

    def test_codigo_cero_con_fallos_queda_rojo_completo(self):
        with self.assertRaises(ValueError) as ctx:
            self._correr(JUNIT_FALSA, 0, incremental=False)
        self.assertIn("gate rechazado", str(ctx.exception))
        fila = self.filas[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["tests"], CONTEO_FALSA)

    def test_codigo_cero_con_fallos_queda_rojo_incremental(self):
        with self.assertRaises(ValueError) as ctx:
            self._correr(JUNIT_FALSA, 0, incremental=True)
        self.assertIn("gate incremental rechazado", str(ctx.exception))
        fila = self.filas[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["modo"], "incremental")
        self.assertEqual(fila["tests"], CONTEO_FALSA)

    def test_codigo_cero_con_errores_queda_rojo(self):
        with self.assertRaises(ValueError):
            self._correr(JUNIT_ERROR, 0, incremental=False)
        self.assertEqual(self.filas[-1]["resultado"], "rojo")
        self.assertEqual(self.filas[-1]["tests"]["errores"], 1)

    def test_fixtures_anidados_no_tumban_la_suite_verde(self):
        self._correr(JUNIT_ANIDADA, 0, incremental=False, salida=SALIDA_ANIDADA, sha="TIP-A")
        self.assertEqual(self.filas[-1]["resultado"], "ok")
        self.assertEqual(self.filas[-1]["tests"], CONTEO_VERDE)
        self._correr(JUNIT_ANIDADA, 0, incremental=True, salida=SALIDA_ANIDADA, sha="TIP-B")
        self.assertEqual(self.filas[-1]["resultado"], "ok-incremental")
        self.assertEqual(self.filas[-1]["tests"], CONTEO_VERDE)
        self.assertNotIn("log", self.filas[-1])

    def test_conteo_toma_la_principal_del_log_de_la_pr364(self):
        resumen, _ = self.politica(JUNIT_PR364)
        self.assertEqual(frontera.conteo(resumen), CONTEO_PR364)
        self.assertTrue(dw_gate._conteo_con_fallos(frontera.conteo(resumen)))
        verde, _ = self.politica(JUNIT_ANIDADA)
        self.assertEqual(frontera.conteo(verde), CONTEO_VERDE)
        self.assertFalse(dw_gate._conteo_con_fallos(frontera.conteo(verde)))


if __name__ == "__main__":
    unittest.main()
