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
import indice_arbol  # noqa: E402 — SUITE-RAPIDA-A: índice único del árbol real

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
            r = _correr([str(SCRIPTS / "relay.py"), "wake", "--help"], cwd=cwd)  # entrada única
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
            "import wakeup.wake as despertar\n"  # puente retirado: el destino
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

    @lento('subprocess: carga de test_wake, test_despertar* y test_lanzar* en intérprete propio')
    def test_criterio_4_seleccion_sigue_verde(self):
        # El defecto está en el IMPORT: `test_wake` primero y los test_lanzar
        # anteponen adapters/opencode al sys.path, que hace sombra a `harness`.
        # Cargar los 20 módulos en el mismo orden ya detecta la sombra; los 20
        # completos los corre el gate en esta misma pasada, así que aquí solo
        # se ejecuta el primer caso de cada módulo.
        # SUITE-RAPIDA-A: el listado de módulos sale del índice único (mismo
        # conjunto y mismo orden que los glob directos).
        modulos = (["integration.cli.test_wake"]
                   + indice_arbol.stems_tests("test_despertar*.py")
                   + indice_arbol.stems_tests("test_lanzar*.py"))
        sonda = (
            "import unittest, unittest.loader\n"
            f"modulos = {modulos!r}\n"
            "cargador = unittest.TestLoader()\n"
            "suite = cargador.loadTestsFromNames(modulos)\n"
            "por_modulo, rotos = {}, []\n"
            "def aplanar(s):\n"
            "    for caso in s:\n"
            "        if isinstance(caso, unittest.TestSuite):\n"
            "            aplanar(caso)\n"
            "        elif isinstance(caso, unittest.loader._FailedTest):\n"
            "            rotos.append(str(caso))\n"
            "        else:\n"
            "            por_modulo.setdefault(caso.__class__.__module__, []).append(caso)\n"
            "aplanar(suite)\n"
            "if rotos:\n"
            "    print('[carga-rota] ' + ', '.join(rotos))\n"
            "    raise SystemExit(1)\n"
            "elegidos = [sorted(v, key=lambda c: c.id())[0] for v in por_modulo.values()]\n"
            "if len(elegidos) != len(modulos):\n"
            "    print('[carga-incompleta] %d de %d' % (len(elegidos), len(modulos)))\n"
            "    raise SystemExit(1)\n"
            "r = unittest.TextTestRunner(verbosity=0).run(unittest.TestSuite(elegidos))\n"
            "raise SystemExit(0 if r.wasSuccessful() else 1)\n"
        )
        r = _correr(["-c", sonda], cwd=HERE)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)


if __name__ == "__main__":
    unittest.main()
