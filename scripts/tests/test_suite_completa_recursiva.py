"""ESTRUCTURA-SUITE-RECURSIVA: `es_suite_completa` cuenta todo el árbol de tests.

Dos candados, ambos unitarios (sin procesos reales): (1) una selección chica
sobre un árbol con los tests repartidos en subcarpetas NO es suite completa;
(2) con todo en la raíz el veredicto es idéntico al de la lógica plana de hoy.
"""
CANDADO_GLOBAL = True

import fnmatch
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate.queue as gate_cola  # noqa: E402


def _veredicto_plano(argv, m):
    """La lógica de hoy (pre-fix), sobre la lista plana `m` de la raíz."""
    a = list(argv)[1:]
    if "-k" in a or not (any(r in a for r in ("discover", "unittest", "afectados", "pytest")) or "pytest" in str(argv[0])):
        return False
    p = "discover" in a and "-p" in a and a.index("-p") + 1 < len(a)
    n = (sum(fnmatch.fnmatch(x, a[a.index("-p") + 1]) for x in m) if p
         else sum(x.endswith(".py") or "::" in x or "." in x and "/" not in x for x in a))
    return n * 2 >= len(m) if p else (not n or n * 2 >= len(m))


class SuiteCompletaRecursivaTest(unittest.TestCase):
    def test_seleccion_chica_con_tests_en_subcarpetas(self):
        # 40 test_*.py repartidos en subcarpetas; la raíz no tiene ninguno.
        # Sobre main (os.listdir plano) el total es 0 y 2 seleccionados pasan
        # como suite completa: este candado queda rojo. Con el fix el total es
        # 40 y 2*2 < 40: no es suite completa.
        with tempfile.TemporaryDirectory() as d:
            for subcarpeta in ("unit", "integration", "unit/core", "integration/core"):
                ruta = Path(d, subcarpeta)
                ruta.mkdir(parents=True)
                for i in range(10):
                    Path(ruta, f"test_mod{i}.py").write_text("")
            self.assertFalse(
                list(Path(d).glob("test_*.py")), "la raíz debe quedar sin tests")
            self.assertEqual(len(list(Path(d).rglob("test_*.py"))), 40)
            argv = ["python_unittest.py", "afectados",
                    "unit.core.test_mod0", "integration.core.test_mod1"]
            self.assertFalse(gate_cola.es_suite_completa(argv, directorio=d), argv)

    def test_raiz_igual_que_hoy(self):
        # Con todos los tests en la raíz, contar el árbol da el mismo total.
        # Comparar contra la lógica plana replicada mantiene el candado verde
        # antes y después del fix.
        with tempfile.TemporaryDirectory() as d:
            m = []
            for i in range(6):
                nombre = f"test_mod{i}.py"
                Path(d, nombre).write_text("")
                m.append(nombre)
            casos = (
                ["unittest", "discover", "-s", d],
                ["unittest", "discover", "-s", d, "-p", "test_mod0.py"],
                ["unittest", "discover", "-s", d, "-p", "test_*.py"],
                ["python_unittest.py", "afectados", "test_mod0", "test_mod1"],
                ["unittest", "test_mod0.Caso.test_x"],
                ["unittest", "discover", "-s", d, "-k", "rapido"],
            )
            for argv in casos:
                self.assertEqual(
                    gate_cola.es_suite_completa(argv, directorio=d),
                    _veredicto_plano(argv, m), argv)


if __name__ == "__main__":
    unittest.main()
