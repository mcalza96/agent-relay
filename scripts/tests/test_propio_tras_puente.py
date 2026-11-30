#!/usr/bin/env python3
"""PROPIO-TRAS-PUENTE: `despertar._propio()` resuelve el lanzador tras la #693.

Criterios 1 a 3, cada uno en intérprete propio: el defecto dependía de que otro
test importara `lanzar` antes, así que correr todo en un solo proceso esconde
la regresión. `env` mínimo y cwd temporal (criterios 1 y 2) para no heredar
configuración ni imports del proceso que corre la suite. El criterio 4 corre la
selección como lo hace el gate, en un solo intérprete con `test_wake` primero.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from integracion import integracion
from worktree_fixture import lento

CANDADO_GLOBAL = True  # el criterio 4 recorre scripts/tests con HERE.glob

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
ENV = {"HOME": os.environ.get("HOME", ""), "PATH": os.environ.get("PATH", "")}


def _correr(argv, *, cwd, timeout=180):
    return subprocess.run([sys.executable, *argv], cwd=str(cwd), env=ENV,
                          capture_output=True, text=True, timeout=timeout)


@integracion
class PropioTrasPuenteTest(unittest.TestCase):
    @lento('subprocess: wake.py --help en intérprete nuevo, env mínimo y cwd temporal')
    def test_criterio_1_wake_help_arranca_sin_attributeerror(self):
        with tempfile.TemporaryDirectory() as cwd:
            r = _correr([str(SCRIPTS / "wake.py"), "--help"], cwd=cwd)
        self.assertNotIn("AttributeError", r.stderr)
        self.assertIn("Subcomando `relay wake`", r.stderr)
        # `cli/wake.main` devuelve 2 para un `--help` suelto desde antes de la
        # #693 (mismo contrato que test_dist_bin comprueba en el .pyz). Lo que
        # cambia el fix es que el módulo importa y muestra el uso, sin traceback.
        self.assertEqual(r.returncode, 2, r.stderr)

    @lento('subprocess: sonda de despertar._propio() en intérprete nuevo y env mínimo')
    def test_criterio_2_propio_sin_import_previo(self):
        sonda = (
            "import sys\n"
            f"sys.path.insert(0, {str(SCRIPTS)!r})\n"
            "import despertar\n"
            "print(despertar._propio())\n"
        )
        with tempfile.TemporaryDirectory() as cwd:
            r = _correr(["-c", sonda], cwd=cwd)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.strip(), r.stderr)

    @lento('subprocess: dos casos de test_wake en intérprete nuevo desde scripts/tests')
    def test_criterio_3_barrido_en_check_en_intérprete_nuevo(self):
        r = _correr(["-m", "unittest", "integration.cli.test_wake.BarridoCheckTest",
                     "integration.cli.test_wake.BarridoEnCheckTest"], cwd=HERE)
        self.assertEqual(r.returncode, 0, r.stderr)

    @lento('subprocess: selección de test_wake, test_despertar* y test_lanzar* en intérprete propio')
    def test_criterio_4_seleccion_sigue_verde(self):
        # `test_wake` primero: varios test_lanzar anteponen adapters/opencode al
        # sys.path y, aislados, hacen sombra al puerto `harness` (fallo de
        # orden previo a la #693, no de este fix). El gate corre la selección
        # en un solo intérprete, que es lo que este criterio comprueba.
        modulos = (["integration.cli.test_wake"]
                   + sorted(p.stem for p in HERE.glob("test_despertar*.py"))
                   + sorted(p.stem for p in HERE.glob("test_lanzar*.py")))
        r = _correr(["-m", "unittest", *modulos], cwd=HERE, timeout=600)
        self.assertEqual(r.returncode, 0, r.stderr)


if __name__ == "__main__":
    unittest.main()
