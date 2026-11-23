"""TICK-MODULO-UNICO (dueño, 2026-11-23): el tick ve una sola copia de la política.

Al correr `adapters/opencode/lanzar.py` como script, el núcleo se carga como
`lanzar_nucleo` y recibe PROPIO = "opencode". `wake_nucleo.estado_pedido` hace
`from lanzar import _puerto`. Si `lanzar` no es ese mismo módulo, se carga una
segunda copia de scripts/lanzar.py con PROPIO = None: los pedidos sin campo
harness quedan «desconocido», cuentan para el cupo y el tick lo ve lleno
(medido el 2026-11-23: 10/10 con 3 devs vivos, despacho detenido).
"""
import os
import subprocess
import sys
import tempfile
import unittest

from integracion import integracion

HERE = os.path.dirname(os.path.abspath(__file__))
ADAPTER = os.path.normpath(os.path.join(HERE, "../../adapters/opencode/lanzar.py"))

# Igual que el plugin: el adapter corre como __main__ y él mismo antepone scripts/.
SONDA = f"""
import runpy, sys
sys.argv = ["lanzar.py", "--help"]
try:
    runpy.run_path({ADAPTER!r}, run_name="__main__")
except SystemExit:
    pass
import lanzar
print(lanzar is sys.modules["lanzar_nucleo"], lanzar.PROPIO)
"""


@integracion
class TickModuloUnico(unittest.TestCase):
    def test_import_lanzar_en_el_tick_es_el_nucleo_configurado(self):
        with tempfile.TemporaryDirectory() as cwd:
            out = subprocess.run([sys.executable, "-c", SONDA], cwd=cwd,
                                 capture_output=True, text=True, timeout=120)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(out.stdout.strip().splitlines()[-1], "True opencode", out.stdout + out.stderr)


if __name__ == "__main__":
    unittest.main()
