"""ROJO-INCREMENTAL-MUDO: el rojo de la entrega nombra el test que falló.

Candados (unitarios con dobles: ni suite real, ni git real, ni gestión real):
- el detalle del rechazo incremental nombra hasta 3 FAIL/ERROR (rojo-sin-fix:
  antes el detalle decía solo «gate incremental rechazado (1)»);
- el rojo incremental deja `fallos`, `tests` y el log con el FAIL;
- TODA corrida (incremental o completa, roja o verde) deja su log en gate-logs/;
- un `Ran 429 … FAILED` intercalado con un `Ran 2079 … OK` final cuenta 2079/0,
  no la sub-corrida.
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

FALLOS = [
    "FAIL: test_uno (test_a.A.test_uno)",
    "FAIL: test_dos (test_a.A.test_dos)",
    "ERROR: test_tres (test_a.A.test_tres)",
]
SALIDA_ROJA = (
    "..F.FE.\n"
    + "".join(
        "======================================================================\n"
        f"{f}\n"
        "----------------------------------------------------------------------\n"
        "Traceback (most recent call last):\n"
        "  File \"test_a.py\", line 9, in test\n"
        "AssertionError: 1 != 2\n\n"
        for f in FALLOS)
    + "----------------------------------------------------------------------\n"
    + "Ran 2079 tests in 3.210s\n\n"
    + "FAILED (failures=2, errors=1)\n"
)
SALIDA_VERDE = "Ran 2079 tests in 3.210s\n\nOK\n"
CONTEO_ROJO = {"corridos": 2079, "fallidos": 2, "errores": 1, "saltados": 0}
CONTEO_VERDE = {"corridos": 2079, "fallidos": 0, "errores": 0, "saltados": 0}


class RojoIncrementalMudoTest(unittest.TestCase):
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
            return "ARBOL"
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return str(self.gitdir)
        if a[:3] == ["ls-tree", "-r", "--name-only"]:
            # Un solo módulo de test en el árbol: la selección no llega al umbral.
            return "scripts/tests/test_otro.py\n"
        raise AssertionError(f"git inesperado: {a!r}")

    def _parches(self, salida, codigo, incremental):
        def corre(*_a, **_k):
            sys.stdout.write(salida)
            return codigo

        return (
            patch.object(dw_gate, "git", side_effect=self._git),
            patch.object(dw_gate, "_commit", side_effect=lambda p, s: s),
            patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: self.filas.append(f)),
            patch.object(dw_gate, "_verificar_gate", return_value=(codigo, None, salida)),
            patch.object(dw_gate, "_correr_en_temporal", side_effect=corre if incremental else None),
            patch.object(dw_gate.sys, "stdout", new=io.StringIO()),
        )

    def _correr(self, salida, codigo, incremental):
        parches = self._parches(salida, codigo, incremental)
        for parche in parches:
            parche.start()
        try:
            if incremental:
                return dw_gate._gate_incremental(self.proyecto, "TIP", ["test_a"], "b" * 40, pr=9)
            return dw_gate.gate(self.proyecto, "TIP", ticket="T-1", pr=7)
        finally:
            for parche in reversed(parches):
                parche.stop()

    def _ruta_log(self):
        return Path(self.gestion, ".sesiones", "gate-logs", "TIP.log")

    # Candado rojo-sin-fix: el detalle antes no nombraba ningún test.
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
        cuarto = "FAIL: test_cuatro (test_a.A.test_cuatro)"
        salida = SALIDA_ROJA.replace(
            "Ran 2079 tests in 3.210s",
            "======================================================================\n"
            + cuarto + "\n"
            + "----------------------------------------------------------------------\n"
            + "AssertionError: 1 != 2\n\n"
            + "Ran 2079 tests in 3.210s")
        with self.assertRaises(ValueError) as ctx:
            self._correr(salida, 1, incremental=True)
        detalle = str(ctx.exception)
        for id_fallo in FALLOS:
            self.assertIn(id_fallo, detalle)
        self.assertNotIn("test_cuatro", detalle)

    # El rojo incremental ya no es mudo: fila y log con la causa.
    def test_rojo_incremental_deja_fallos_tests_y_log(self):
        with self.assertRaises(ValueError):
            self._correr(SALIDA_ROJA, 1, incremental=True)
        fila = self.filas[-1]
        self.assertEqual(fila["fallos"], FALLOS)
        self.assertEqual(fila["tests"], CONTEO_ROJO)
        self.assertEqual(fila["modo"], "incremental")
        texto = self._ruta_log().read_text(encoding="utf-8")
        for id_fallo in FALLOS:
            self.assertIn(id_fallo, texto)
        self.assertIn("Ran 2079 tests", texto)
        self.assertEqual(fila["log"], str(self._ruta_log()))

    # Toda corrida deja su log, también la verde (la fila verde no lo cita).
    def test_corrida_verde_completa_deja_log(self):
        self._correr(SALIDA_VERDE, 0, incremental=False)
        self.assertEqual(self.filas[-1]["tests"], CONTEO_VERDE)
        self.assertNotIn("log", self.filas[-1])
        self.assertEqual(self._ruta_log().read_text(encoding="utf-8"), SALIDA_VERDE)

    def test_corrida_verde_incremental_deja_log(self):
        self.assertEqual(self._correr(SALIDA_VERDE, 0, incremental=True), "TIP")
        fila = self.filas[-1]
        self.assertEqual(fila["resultado"], "ok-incremental")
        self.assertEqual(fila["tests"], CONTEO_VERDE)
        self.assertNotIn("log", fila)
        self.assertEqual(self._ruta_log().read_text(encoding="utf-8"), SALIDA_VERDE)

    def test_conteo_viene_del_resumen_final_no_de_la_subcorrida(self):
        intercalada = ("Ran 429 tests in 1.000s\n\nFAILED (failures=3)\n"
                       "Ran 2079 tests in 300.0s\n\nOK\n")
        self.assertEqual(dw_gate._conteo_unittest(intercalada), CONTEO_VERDE)
        self._correr(intercalada, 0, incremental=False)
        self.assertEqual(self.filas[-1]["tests"], CONTEO_VERDE)
        self.assertEqual(self._ruta_log().read_text(encoding="utf-8"), intercalada)


if __name__ == "__main__":
    unittest.main()
