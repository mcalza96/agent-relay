"""Núcleo del gate sin lenguaje (GATE-NUCLEO, cierre del plan núcleo-testing).

Candados que el núcleo debe sostener tras mover la selección al adapter y
sacar los tiempos del cronómetro del fixture:

- `dw/gate.py` no inyecta el cronómetro ni importa `unittest`;
- `frontera.py` no puentea al fixture para instalarlo;
- el kit del contrato no deja ningún caso `pendiente`.

Sin procesos, sin red y sin tocar la gestión real: solo AST y lectura de
fuentes, igual que el test de cero menciones que lo acompaña.
"""
import ast
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parents[2]


class NucleoSinLenguajeTest(unittest.TestCase):
    def _fuente(self, relativa):
        return (SCRIPTS / relativa).read_text(encoding="utf-8")

    def test_gate_no_inyecta_el_cronometro(self):
        fuente = self._fuente("gate/runner.py")
        self.assertNotIn("entorno_duraciones", fuente)
        self.assertNotIn("SCRUM_TEST_DURACIONES", fuente)

    def test_gate_no_importa_unittest(self):
        arbol = ast.parse(self._fuente("gate/runner.py"))
        importados = set()
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Import):
                importados.update(a.name.split(".")[0] for a in nodo.names)
            elif isinstance(nodo, ast.ImportFrom) and nodo.module:
                importados.add(nodo.module.split(".")[0])
        self.assertNotIn("unittest", importados)

    def test_frontera_no_puentea_el_fixture_de_duraciones(self):
        import gate.boundary as frontera
        self.assertFalse(hasattr(frontera, "entorno_duraciones"))

    def test_kit_del_contrato_sin_casos_pendientes(self):
        arbol = ast.parse(self._fuente("tests/integration/gate/test_gate_contrato.py"))
        pendientes = [n.name for n in ast.walk(arbol)
                      if isinstance(n, (ast.FunctionDef, ast.ClassDef))
                      and "pendiente" in n.name.lower()]
        self.assertEqual(pendientes, [])


if __name__ == "__main__":
    unittest.main()
