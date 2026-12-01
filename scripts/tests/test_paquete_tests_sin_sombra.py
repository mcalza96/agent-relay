"""PAQUETE-TESTS-SIN-SOMBRA: los paquetes de tests no tapan el `dist`/`harness` de producción.

Un solo intérprete nuevo (ni git ni red), con el `sys.path` armado como el
`_BOOTSTRAP` del gate, hace dos cosas:

1. Reproducción: importa `publicar` → `dist_bin` → `skill_sigue_main` y después
   `dist.update` debe resolver a `scripts/dist/update.py`. Sin el fix, un
   `sys.modules.pop` huérfano más un insert de `scripts/tests/unit` hacen
   que `dist` vuelva a resolverse al paquete regular de tests y falle.
2. Invariante: importa (sin correrlos) todos los `test_*` de `unit/` e
   `integration/` en orden alfabético y comprueba que ningún nombre de
   subpaquete (sacado del árbol, no a mano) resuelve bajo `scripts/tests`.

Candado global: recorre el árbol de tests; el gate incremental lo corre siempre.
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

CANDADO_GLOBAL = True  # recorre el árbol de tests; el gate incremental lo corre siempre

_HIJO = r'''
import importlib
import importlib.util
import json
import os
import sys
import traceback

cwd, scripts, tests, nucleo = sys.argv[1:5]
# Mismo orden de inserción que `_BOOTSTRAP` de adapters/gate/python_parallel.py.
for ruta in (cwd, scripts, tests, nucleo):
    if ruta and ruta not in sys.path:
        sys.path.insert(0, ruta)
os.environ["DW_PARALELO_ACTIVO"] = "1"
os.environ["PATH"] = os.environ.get("PATH", "") + os.pathsep + "dw-paralelo-activo"

resultado = {"dist_update": None, "subpaquetes": [], "resoluciones": {}, "fallos": []}


def falla(exc):
    resultado["error"] = "%s: %s" % (type(exc).__name__, exc)
    print(json.dumps(resultado))
    traceback.print_exc()
    sys.exit(1)


try:
    for nombre in ("integration.dist.test_publicar",
                   "integration.dist.test_dist_bin",
                   "unit.dist.test_skill_sigue_main"):
        importlib.import_module(nombre)
    import dist.update
    resultado["dist_update"] = os.path.realpath(dist.update.__file__)
except Exception as exc:
    falla(exc)

raices = (os.path.join(tests, "unit"), os.path.join(tests, "integration"))
subpaquetes = sorted({entrada for raiz in raices
                      for entrada in (os.listdir(raiz) if os.path.isdir(raiz) else [])
                      if os.path.isfile(os.path.join(raiz, entrada, "__init__.py"))})
resultado["subpaquetes"] = subpaquetes

modulos = []
for raiz in raices:
    for carpeta, _, archivos in os.walk(raiz):
        for archivo in archivos:
            if archivo.startswith("test_") and archivo.endswith(".py"):
                relativa = os.path.relpath(os.path.join(carpeta, archivo), tests)
                modulos.append(relativa[:-3].replace(os.sep, "."))
try:
    for nombre in sorted(modulos):
        importlib.import_module(nombre)
except Exception as exc:
    falla(exc)


def bajo_tests(ruta):
    return os.path.realpath(ruta).startswith(os.path.realpath(tests) + os.sep)


for nombre in subpaquetes:
    ubicaciones = []
    try:
        spec = importlib.util.find_spec(nombre)
    except (ImportError, ValueError) as exc:
        resultado["fallos"].append("%s: find_spec: %s" % (nombre, exc))
        spec = None
    if spec is not None:
        ubicaciones.extend(spec.submodule_search_locations or [])
        if spec.origin:
            ubicaciones.append(spec.origin)
    modulo = sys.modules.get(nombre)
    if modulo is not None:
        ubicaciones.extend(getattr(modulo, "__path__", None) or [])
        if getattr(modulo, "__file__", None):
            ubicaciones.append(modulo.__file__)
    resultado["resoluciones"][nombre] = sorted(os.path.realpath(u) for u in ubicaciones)
    for ubicacion in ubicaciones:
        if bajo_tests(ubicacion):
            resultado["fallos"].append("%s resuelve bajo scripts/tests: %s"
                                       % (nombre, ubicacion))

print(json.dumps(resultado))
'''


def _correr_hijo():
    """Un único subprocess de Python: el intérprete nuevo del invariante (T1)."""
    return subprocess.run(
        [sys.executable, "-c", _HIJO, os.getcwd(), str(_SCRIPTS),
         str(_TESTS), str(_NUCLEO)],
        cwd=str(_SCRIPTS), capture_output=True, text=True, timeout=120)


@integracion
@lento("un solo intérprete nuevo: importa los módulos de tests y resuelve dist.update")
class PaqueteTestsSinSombraTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.proceso = _correr_hijo()
        lineas = [linea for linea in cls.proceso.stdout.splitlines()
                  if linea.startswith("{")]
        cls.resultado = json.loads(lineas[-1]) if lineas else {}

    def test_reproduccion_dist_update(self):
        self.assertEqual(self.proceso.returncode, 0, self.proceso.stderr)
        self.assertEqual(self.resultado.get("dist_update"),
                         str(_SCRIPTS / "dist" / "dist/update.py"),
                         self.proceso.stderr)

    def test_invariante_subpaquetes_del_arbol(self):
        self.assertEqual(self.proceso.returncode, 0, self.proceso.stderr)
        self.assertIn("dist", self.resultado["subpaquetes"])
        self.assertIn("harness", self.resultado["subpaquetes"])
        self.assertEqual(self.resultado["fallos"], [], self.proceso.stderr)


if __name__ == "__main__":
    unittest.main()
