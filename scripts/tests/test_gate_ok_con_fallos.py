#!/usr/bin/env python3
"""GATE-OK-CON-FALLOS: un `ok` con fallos en la suite principal nunca queda ok.

Candados unitarios con dobles (ni suite real, ni git real, ni gestión real):
- el veredicto, completo e incremental, es rojo si el código es distinto de 0
  **o** si el conteo de la principal trae fallidos/errores, aunque el código sea 0;
- una suite verde con `FAILED` de fixtures anidados sigue ok;
- `_conteo_unittest` lee la principal del log real de la PR 364 (2164/18/9),
  no los `FAILED` anidados que imprimen los fixtures (principal verde: 0/0).
"""
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate as dw_gate  # noqa: E402

# Extracto literal de .sesiones/gate-logs/1ed06c976faa.log:1392-1430 (PR 364).
# Principal FAILED (failures=18, errors=9) y, detrás, FAILED anidados de fixtures.
LOG_PR364 = (
    "FAIL: test_ticket_sin_choque_con_pr_es_lanzable "
    "(test_pm_sigue_con_pr.PMSigueConPRTest.test_ticket_sin_choque_con_pr_es_lanzable)\n"
    "AssertionError: False is not true\n\n"
    "----------------------------------------------------------------------\n"
    "Ran 2164 tests in 277.855s\n\n"
    "FAILED (failures=18, errors=9, skipped=1)\n"
    "[turno-cola] turno heredado del gate\n"
    "Ran 1 test in 0.000s\n\n"
    "FAILED (failures=1)\n"
)
CONTEO_PR364 = {"corridos": 2164, "fallidos": 18, "errores": 9, "saltados": 1}

# Un gate falso: la principal falla y el proceso sale con 0.
SALIDA_FALSA = "Ran 10 tests in 0.010s\n\nFAILED (failures=1)\n"
CONTEO_FALSA = {"corridos": 10, "fallidos": 1, "errores": 0, "saltados": 0}
SALIDA_ERROR = "Ran 10 tests in 0.010s\n\nFAILED (errors=1)\n"

# Principal verde; los únicos FAILED son de fixtures anidados que el test captura.
SALIDA_ANIDADA = (
    "Ran 2164 tests in 277.855s\n\n"
    "OK (skipped=1)\n"
    "Ran 1 test in 0.000s\n\n"
    "FAILED (failures=1)\n"
    "Ran 1 test in 0.001s\n\n"
    "OK\n"
)
CONTEO_VERDE = {"corridos": 2164, "fallidos": 0, "errores": 0, "saltados": 1}


class GateOkConFallosTest(unittest.TestCase):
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
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.filas = []

    def _git(self, proyecto, *args):
        a = list(args)
        if a[0] == "rev-parse" and a[1].endswith("^{tree}"):
            return "ARBOL-" + a[1].split("^")[0]  # un árbol por SHA: sin caché entre etapas
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return str(self.gitdir)
        if a[:3] == ["ls-tree", "-r", "--name-only"]:
            return "scripts/tests/test_otro.py\n"
        raise AssertionError(f"git inesperado: {a!r}")

    def _correr(self, salida, codigo, incremental, sha="TIP"):
        def corre(*_a, **_k):
            return codigo, salida

        parches = (
            patch.object(dw_gate, "git", side_effect=self._git),
            patch.object(dw_gate, "_commit", side_effect=lambda p, s: s),
            patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: self.filas.append(f)),
            patch.object(dw_gate, "_verificar_gate", return_value=(codigo, None, salida)),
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
            self._correr(SALIDA_FALSA, 0, incremental=False)
        self.assertIn("gate rechazado", str(ctx.exception))
        fila = self.filas[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["tests"], CONTEO_FALSA)

    def test_codigo_cero_con_fallos_queda_rojo_incremental(self):
        with self.assertRaises(ValueError) as ctx:
            self._correr(SALIDA_FALSA, 0, incremental=True)
        self.assertIn("gate incremental rechazado", str(ctx.exception))
        fila = self.filas[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["modo"], "incremental")
        self.assertEqual(fila["tests"], CONTEO_FALSA)

    def test_codigo_cero_con_errores_queda_rojo(self):
        with self.assertRaises(ValueError):
            self._correr(SALIDA_ERROR, 0, incremental=False)
        self.assertEqual(self.filas[-1]["resultado"], "rojo")
        self.assertEqual(self.filas[-1]["tests"]["errores"], 1)

    def test_fixtures_anidados_no_tumban_la_suite_verde(self):
        self._correr(SALIDA_ANIDADA, 0, incremental=False, sha="TIP-A")
        self.assertEqual(self.filas[-1]["resultado"], "ok")
        self.assertEqual(self.filas[-1]["tests"], CONTEO_VERDE)
        self._correr(SALIDA_ANIDADA, 0, incremental=True, sha="TIP-B")
        self.assertEqual(self.filas[-1]["resultado"], "ok-incremental")
        self.assertEqual(self.filas[-1]["tests"], CONTEO_VERDE)
        self.assertNotIn("log", self.filas[-1])

    def test_conteo_toma_la_principal_del_log_de_la_pr364(self):
        self.assertEqual(dw_gate._conteo_unittest(LOG_PR364), CONTEO_PR364)
        self.assertTrue(dw_gate._conteo_con_fallos(dw_gate._conteo_unittest(LOG_PR364)))
        # Los únicos FAILED son los anidados: la principal cerró OK.
        self.assertEqual(dw_gate._conteo_unittest(SALIDA_ANIDADA), CONTEO_VERDE)
        self.assertFalse(dw_gate._conteo_con_fallos(dw_gate._conteo_unittest(SALIDA_ANIDADA)))


if __name__ == "__main__":
    unittest.main()
