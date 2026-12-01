"""GATE-SELECTOR-SUBCARPETA: un test cambiado bajo subcarpeta se elige a sí mismo.

Antes del fix, `_modulos_afectados` sembraba `elegidos` solo con los tests cuyo
nombre punteado estaba en `alcanzados` (stems de los archivos cambiados). Un
test bajo `unit/gate/` se llama `unit.gate.test_selector_subcarpeta`, que no
está en `{test_selector_subcarpeta}`: una rama de solo-tests bajo subcarpeta
quedaba con selección vacía y la entrega caía en rojo `sin-resultados` (G-2080).
Con el fix, los tests cambiados se siembran por su nombre punteado, sin tocar
el resto de la selección. Todo con `git` doble y árbol en memoria: sin red.
"""
import unittest
from unittest.mock import patch

from gate import runner as dw_gate  # noqa: E402


class SelectorSubcarpetaTest(unittest.TestCase):
    """Cambio de solo-tests bajo subcarpeta: el test cambiado queda elegido."""

    ARBOL = {
        "scripts/tests/unit/gate/__init__.py": "",
        "scripts/tests/unit/gate/test_selector_subcarpeta.py": "import unittest\n",
        "scripts/tests/test_raiz.py": "import unittest\n",
    }
    CAMBIADO = "scripts/tests/unit/gate/test_selector_subcarpeta.py\n"

    def _git(self, project, *args):
        if args[0] == "diff":
            return self.CAMBIADO
        if args[0] == "ls-tree":
            return "\n".join(self.ARBOL) + "\n"
        if args[0] == "show":
            return self.ARBOL[args[1].split(":", 1)[1]]
        raise AssertionError(f"git inesperado: {args!r}")

    def test_test_cambiado_en_subcarpeta_queda_elegido(self):
        from core import receipt_contract as contrato
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(contrato, "compartidos", return_value=set()):
            modulos, motivo = dw_gate._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        self.assertIn("unit.gate.test_selector_subcarpeta", modulos)


if __name__ == "__main__":
    unittest.main()
