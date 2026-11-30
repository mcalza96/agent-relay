"""RUTAS-HOMONIMAS: cada ruta se importa con nombre único, no con el nombre pelado.

Dos archivos con el mismo nombre en carpetas distintas corren en una sola
corrida. Antes del fix, `discover(dirname, basename)`fijaba `top_level_dir` en
la carpeta de cada ruta, importaba el módulo como `test_homonimo_runner_gw` y el
segundo `discover` chocaba en `sys.modules` (ImportError, JUnit no escrito).
Aquí se corre el adapter en un intérprete propio y se lee el JUnit: los dos
casos tienen que aparecer juntos.
"""
import os
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

from integracion import integracion
from worktree_fixture import lento

RAIZ = Path(__file__).resolve().parents[4]
ADAPTER = RAIZ / "adapters" / "gate" / "python_unittest.py"
NOMBRE = "test_homonimo_runner_gw.py"
CUERPO = (
    "import unittest\n\n"
    "class {clase}(unittest.TestCase):\n"
    "    def test_de_{carpeta}(self):\n"
    "        self.assertTrue(True)\n"
)


def _correr_adapter(rutas, junit, raiz):
    """Lanza el adapter en un intérprete propio; único punto con subprocess."""
    entorno = dict(os.environ)
    entorno.pop("DW_PARALELO_ACTIVO", None)
    entorno["PATH"] = os.pathsep.join(
        parte for parte in entorno.get("PATH", "").split(os.pathsep)
        if parte and parte != "dw-paralelo-activo")
    return subprocess.run(
        [sys.executable, str(ADAPTER), "correr", "--junit", str(junit),
         "--workers", "2", "--", *rutas],
        cwd=str(raiz), capture_output=True, text=True, timeout=120, env=entorno)


@integracion
class RunnerHomonimosTest(unittest.TestCase):
    def _arbol(self, base):
        tests = base / "tests"
        for carpeta in ("gprimero", "gsegundo"):
            rama = tests / carpeta / "observe"
            rama.mkdir(parents=True)
            for paquete in (tests, tests / carpeta, rama):
                init = paquete / "__init__.py"
                if not init.exists():
                    init.write_text("", encoding="utf-8")
            (rama / NOMBRE).write_text(
                CUERPO.format(clase=carpeta.title() + "GWTest", carpeta=carpeta),
                encoding="utf-8")
        return tests

    @lento("corrida real con dos intérpretes: dos homónimos en una sola corrida")
    def test_dos_homonimos_en_la_misma_corrida(self):
        with tempfile.TemporaryDirectory(prefix="homonimos-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            rutas = [str(tests / carpeta / "observe" / NOMBRE)
                     for carpeta in ("gprimero", "gsegundo")]
            junit = base / "junit.xml"
            proc = _correr_adapter(rutas, junit, RAIZ)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertTrue(junit.exists(), proc.stdout + proc.stderr)
            casos = [(caso.get("classname"), caso.get("name"))
                     for caso in ET.parse(junit).getroot().iter("testcase")]
            self.assertEqual(sorted(nombre for _, nombre in casos),
                             ["test_de_gprimero", "test_de_gsegundo"])
            self.assertEqual(len({clase for clase, _ in casos}), 2, casos)
            self.assertIn("[paralelo] junit unido: 2 casos, 0 fallos, 0 errores", proc.stdout)


if __name__ == "__main__":
    unittest.main()
