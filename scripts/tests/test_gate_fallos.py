"""GATE-FALLOS: un gate rojo dice qué test falló, aunque haya resúmenes anidados.

Candado rojo: `test_anidado_ok_entre_fail_y_ran_nombra_el_test` falla sobre main
porque `_fallos_unittest` devuelve None cuando una corrida anidada imprime su
`OK` entre el `FAIL:` de la principal y su `Ran N`.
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
import suite_semaforo  # noqa: E402
from dw import gate as dw_gate  # noqa: E402

FALLOS = "FAIL: test_rompe (test_mod.TestCase)"

# Forma real de unittest: el FAIL de la principal (Ran 12) va arriba y en medio
# se intercala la salida de un subproceso con su propio "Ran 1" / "OK".
SALIDA_ANIDADA = (
    "..s.F.\n"
    "======================================================================\n"
    f"{FALLOS}\n"
    "----------------------------------------------------------------------\n"
    "Traceback (most recent call last):\n"
    '  File "test_mod.py", line 9, in test_rompe\n'
    '    subprocess.run(["python3", "-m", "unittest", "-q"])\n'
    ".\n"
    "----------------------------------------------------------------------\n"
    "Ran 1 test in 0.001s\n"
    "\n"
    "OK\n"
    "  self.assertEqual(1, 2)\n"
    "AssertionError: 1 != 2\n"
    "\n"
    "----------------------------------------------------------------------\n"
    "Ran 12 tests in 3.210s\n"
    "\n"
    "FAILED (failures=1)\n"
)
SALIDA_VERDE = (
    "..s.\n"
    "----------------------------------------------------------------------\n"
    "Ran 12 tests in 3.210s\n"
    "\n"
    "OK\n"
)
SALIDA_NIDO_ROJO = (  # corrida anidada roja ANTES de la principal (forma vieja)
    "FAIL: test_hijo (test_hijo.Test)\n"
    "Ran 1 test in 0.001s\n"
    "FAILED (failures=1)\n"
    f"{FALLOS}\n"
    "Ran 12 tests in 3.210s\n"
    "FAILED (failures=1)\n"
)
SALIDA_TRONCADA = "Ran 12 tests in 3.210s\n\ncola del log sin nombre de test\n"


class GateFallosTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.base = Path(temporal.name)
        self.proyecto = str(self.base / "app")
        os.makedirs(self.proyecto)
        self.gestion = str(self.base / "gestion")
        os.makedirs(self.gestion)
        Path(self.proyecto, ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n')
        self.comunes = self.base / "comunes"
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
             patch.object(suite_semaforo, "con_cupo", lambda **kw: contextlib.nullcontext(0.0)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()), \
             patch.object(dw_gate, "_verificar_gate", return_value=(codigo, None, salida)), \
             patch.object(dw_gate, "_correr_en_temporal", return_value=codigo):
            yield

    # Candado rojo: antes del fix `_fallos_unittest` devuelve None.
    def test_anidado_ok_entre_fail_y_ran_nombra_el_test(self):
        self.assertEqual(dw_gate._fallos_unittest(SALIDA_ANIDADA), [FALLOS])

    def test_nido_rojo_antes_de_la_principal_no_contamina(self):
        self.assertEqual(dw_gate._fallos_unittest(SALIDA_NIDO_ROJO), [FALLOS])

    def test_rojo_completo_deja_el_id_en_fallos(self):
        with self._dobles(SALIDA_ANIDADA, 1), self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7)
        self.assertEqual(self.filas[-1]["fallos"], [FALLOS])

    def test_rojo_incremental_deja_el_id_en_fallos(self):
        def corre(*_a, **_k):
            sys.stdout.write(SALIDA_ANIDADA)
            return 1
        with self._dobles(SALIDA_ANIDADA, 1), \
             patch.object(dw_gate, "_correr_en_temporal", side_effect=corre), \
             self.assertRaises(ValueError):
            dw_gate._gate_incremental(self.proyecto, "TIP", ["test_a"], "b" * 40, pr=9)
        self.assertEqual(self.filas[-1]["fallos"], [FALLOS])
        self.assertEqual(self.filas[-1]["etapa"], "incremental")

    def test_verde_deja_fallos_vacio(self):
        with self._dobles(SALIDA_VERDE, 0):
            self.assertEqual(dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7), "TIP")
        self.assertEqual(self.filas[-1]["fallos"], [])

    def test_rojo_sin_nombre_guarda_el_tail_del_log(self):
        with self._dobles(SALIDA_TRONCADA, 1), self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7)
        fila = self.filas[-1]
        self.assertIsNone(fila["fallos"])
        ruta = Path(fila["fallos_log"])
        self.assertEqual(ruta.name, "7-TIP.log")
        self.assertEqual(ruta.read_text(encoding="utf-8"), SALIDA_TRONCADA)
        self.assertLessEqual(len(ruta.read_text(encoding="utf-8").splitlines()), 200)


if __name__ == "__main__":
    unittest.main()
