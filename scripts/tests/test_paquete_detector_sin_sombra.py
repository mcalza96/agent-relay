"""PAQUETE-TESTS-SIN-SOMBRA-DETECTOR: una sola carga, por nombre con puntos.

Un intérprete nuevo, sin git ni red, comprueba que el detector y el runner
paralelo comparten `_importar_paquete`, que los paquetes bajo `tests/` se cargan
como `unit.dist` / `integration.dist` y que `dist.install` sigue resolviendo a
`scripts/dist/install.py` aunque existan `scripts/tests/*/dist/`.
"""
import json
import os
import subprocess
import sys
import unittest
from pathlib import Path

from integracion import integracion
from worktree_fixture import lento

_TESTS = Path(__file__).resolve().parent
_SCRIPTS = _TESTS.parent
_NUCLEO = _SCRIPTS.parent / "adapters" / "gate"

_HIJO = r'''
import importlib.util
import json
import os
import sys

cwd, scripts, tests, nucleo = sys.argv[1:5]
for ruta in (cwd, scripts, nucleo):
    if ruta not in sys.path:
        sys.path.insert(0, ruta)
import python_parallel as paralelo
import python_unittest as detector

resultado = {
    "mismo": detector._paquete() is paralelo._importar_paquete,
    "carga_propia": hasattr(detector, "_cargar_paquete"),
    "paquetes": {},
    "dist_antes": "dist" in sys.modules,
}
for nombre, sub in (("unit.dist", "unit/dist"), ("integration.dist", "integration/dist")):
    detector._paquete()(os.path.join(tests, sub))
    modulo = sys.modules.get(nombre)
    resultado["paquetes"][nombre] = os.path.realpath(modulo.__file__) if modulo else None
espec = importlib.util.find_spec("dist.install")
resultado["dist_install"] = os.path.realpath(espec.origin) if espec and espec.origin else None
print(json.dumps(resultado))
'''

_RUTA_HIJO = r'''
import importlib.util
import json
import sys

espec = importlib.util.spec_from_file_location("gate_adapter", sys.argv[1])
modulo = importlib.util.module_from_spec(espec)
espec.loader.exec_module(modulo)
print(json.dumps({"carga": hasattr(modulo, "_paquete") and modulo._paquete().__name__ == "_importar_paquete"}))
'''


@integracion
@lento("un solo intérprete nuevo: comprueba la primitiva compartida y la sombra de dist")
class PaqueteDetectorSinSombraTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.proceso = subprocess.run(
            [sys.executable, "-c", _HIJO, os.getcwd(), str(_SCRIPTS),
             str(_TESTS), str(_NUCLEO)],
            cwd=str(_SCRIPTS.parent), capture_output=True, text=True, timeout=60)
        lineas = [linea for linea in cls.proceso.stdout.splitlines()
                  if linea.startswith("{")]
        cls.resultado = json.loads(lineas[-1]) if lineas else {}
        cls.proceso_ruta = subprocess.run(
            [sys.executable, "-c", _RUTA_HIJO, str(_NUCLEO / "python_unittest.py")],
            cwd=str(_SCRIPTS),
            env={"HOME": os.environ.get("HOME", ""), "PATH": os.environ.get("PATH", ""),
                 "PYTHONPATH": str(_SCRIPTS)},
            capture_output=True, text=True, timeout=60)

    def test_una_sola_primitiva(self):
        self.assertEqual(self.proceso.returncode, 0, self.proceso.stderr)
        self.assertTrue(self.resultado["mismo"], self.proceso.stderr)
        self.assertFalse(self.resultado["carga_propia"], self.proceso.stderr)

    def test_paquetes_punteados_y_dist_de_produccion(self):
        self.assertEqual(self.proceso.returncode, 0, self.proceso.stderr)
        self.assertEqual(self.resultado["paquetes"], {
            "unit.dist": str(_TESTS / "unit" / "dist" / "__init__.py"),
            "integration.dist": str(_TESTS / "integration" / "dist" / "__init__.py"),
        }, self.proceso.stderr)
        self.assertFalse(self.resultado["dist_antes"], self.proceso.stderr)
        self.assertEqual(self.resultado["dist_install"],
                         str(_SCRIPTS / "dist" / "install.py"), self.proceso.stderr)

    def test_adapter_cargado_por_ruta_encuentra_la_primitiva(self):
        self.assertEqual(self.proceso_ruta.returncode, 0, self.proceso_ruta.stderr)
        self.assertIn('"carga": true', self.proceso_ruta.stdout, self.proceso_ruta.stderr)


if __name__ == "__main__":
    unittest.main()
