"""FRONTERA-MOVIDOS: la fila de deuda de un módulo movido con puente no es nueva."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import gate.boundary as frontera  # noqa: E402
from worktree import pr_boundary as frontera_pr  # noqa: E402

TABLA = {"dream": ("observe", "dream"), "harness": ("harness", "__init__")}
DIFF = "M\tscripts/dream.py\nA\tscripts/observe/dream.py\nA\tscripts/otro.py"


class FronteraMovidos(unittest.TestCase):
    def test_puente_mas_ruta_nueva_es_renombre(self):
        self.assertEqual(frontera_pr.renames_de_movidos(DIFF, TABLA),
                         {"scripts/observe/dream.py": "scripts/observe/dream.py"})

    def test_sin_ruta_vieja_en_el_diff_no_es_renombre(self):
        self.assertEqual(frontera_pr.renames_de_movidos("A\tscripts/observe/dream.py", TABLA), {})

    def test_la_fila_r5_movida_no_crece(self):
        base = "R5 scripts/dream.py:1384  # CORTE\n"
        head = "R5 scripts/observe/dream.py:1384  # CORTE\n"
        renames = frontera_pr.renames_de_movidos(DIFF, TABLA)
        self.assertEqual(frontera.crece(frontera.renombrar_deuda(base, renames), head), [])
        self.assertNotEqual(frontera.crece(base, head), [])  # sin el arreglo, crece


if __name__ == "__main__":
    unittest.main()
