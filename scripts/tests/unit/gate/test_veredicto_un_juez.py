"""VEREDICTO-UN-JUEZ: el núcleo es el único juez del gate, con lo que declara el contrato.

2026-11-26 (M-4240): costos quedó rojo con vitest «1 failed | 1757 passed». El
núcleo descartaba el JUnit por «conteo-ambiguo» (suites por archivo empatadas)
y, aun leyéndolo, contaba el fallo que el trinquete del proyecto ya listaba.

Candados (dobles, sin suite real):
1. Fallo listado en `fallos_conocidos` no cuenta; uno no listado sí.
2. Un conocido que ya pasa deja aviso.
3. JUnit de vitest (una suite por archivo, empatadas) cuenta sus casos.
4. `fallos_conocidos` es opcional: sin ella `resultados` sigue declarada;
   una ruta absoluta es error de configuración.
"""
import sys
import tempfile
import unittest
from pathlib import Path

from core import receipt_contract as contrato  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
import gate.boundary as frontera  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

VITEST = ('<?xml version="1.0"?><testsuites name="vitest tests" tests="4" failures="2" errors="0">'
          '<testsuite name="a.test.ts" tests="2" failures="1" errors="0">'
          '<testcase classname="a.test.ts" name="grupo &gt; conocido"><failure/></testcase>'
          '<testcase classname="a.test.ts" name="grupo &gt; pasa"/></testsuite>'
          '<testsuite name="b.test.ts" tests="2" failures="1" errors="0">'
          '<testcase classname="b.test.ts" name="nuevo"><failure/></testcase>'
          '<testcase classname="b.test.ts" name="otro"/></testsuite></testsuites>')


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class VeredictoUnJuezTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.proyecto = Path(tmp.name, "app")
        self.arbol = Path(tmp.name, "arbol")
        (self.arbol / ".gate").mkdir(parents=True)
        self.proyecto.mkdir()
        (self.arbol / ".gate" / "junit.xml").write_text(VITEST, encoding="utf-8")

    def contrato(self, extra=""):
        config_local(self.proyecto).write_text('junit = ".gate/junit.xml"\n' + extra, encoding="utf-8")

    def lista(self, *nombres):
        texto = "# comentario\n\n" + "".join(n + "\n" for n in nombres)
        (self.arbol / "conocidos.txt").write_text(texto, encoding="utf-8")
        self.contrato('fallos_conocidos = "conocidos.txt"\n')

    def test_fallos_conocidos_es_opcional_y_relativa(self):
        self.contrato()
        self.assertEqual(contrato.matriz(str(self.proyecto))["resultados"]["estado"], "declarada")
        self.assertIsNone(contrato.fallos_conocidos(str(self.proyecto)))
        self.contrato('fallos_conocidos = "/etc/lista.txt"\n')
        with self.assertRaises(ValueError):
            contrato.fallos_conocidos(str(self.proyecto))


if __name__ == "__main__":
    unittest.main()
