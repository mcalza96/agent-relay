"""VIGILAR-UNICA: una sola vigilancia, la del núcleo (`scripts/vigilar.py`).

Candado estructural: el adapter ya no define las cuatro funciones que antes
duplicaban la política contra la base de opencode; `vigilar.ciclo` es la única
que corre en `--reap`.
"""
import os
import re
import sys
import unittest

HERE = os.path.dirname(__file__)
RAIZ = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(RAIZ, "scripts"))
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
NOMBRES = ("barrer_forms_colgados", "reap_borrados")


def _fuente(relativo):
    with open(os.path.join(RAIZ, relativo), encoding="utf-8") as f:
        return f.read()


class VigilarUnicaTest(unittest.TestCase):
    def test_el_adapter_ya_no_define_la_vigilancia(self):
        fuente = _fuente("adapters/opencode/wake.py")
        for nombre in NOMBRES:
            self.assertIsNone(re.search(r"^def " + nombre + r"\b", fuente, re.M),
                              f"wake.py todavía define {nombre}")

    def test_la_vigilancia_vive_en_el_nucleo(self):
        fuente = _fuente(str(script("vigilar")))
        for nombre in NOMBRES:
            self.assertIsNotNone(re.search(r"^def " + nombre + r"\b", fuente, re.M),
                                 f"vigilar.py ya no define {nombre}")

    def test_las_cuatro_entradas_de_deuda_bajaron(self):
        deuda = _fuente("scripts/frontera.txt")
        for nombre in NOMBRES:
            self.assertNotIn("adapters/opencode/wake.py:" + nombre, deuda)

    def test_el_reap_llama_al_ciclo_del_nucleo(self):
        # El CLI público pasó al núcleo (P10); el reap vive en `relay wake`.
        fuente = _fuente(str(script("wake")))
        self.assertIn("vigilar.ciclo(", fuente)
        self.assertLess(fuente.index("_reap_try_lock"), fuente.index("vigilar.ciclo("))


if __name__ == "__main__":
    unittest.main()
