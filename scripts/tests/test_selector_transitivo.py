"""GATE-ENTREGA-ACOTADA: la entrega elige importadores directos, no la cadena transitiva.

Patrón `SeleccionTest` de test_gate_globales.py: `git` doble, árbol en memoria,
sin red ni procesos. Complementa SELECCION-LEE-FUENTES (rutas literales): aquí
el hueco era el import a través de un intermediario y el puente a `crates/`.
"""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

AQUI = Path(__file__).resolve().parent
sys.path.insert(0, str(AQUI.parent))
from gate import runner as dw_gate  # noqa: E402


class SeleccionTest(unittest.TestCase):
    """`_modulos_afectados` sobre un árbol falso servido por `git` doble."""

    ARBOL = {
        "scripts/mod_cambiado.py": "VALOR = 1\n",
        "scripts/intermedio.py": "import mod_cambiado\n",
        "scripts/core/rust_puente.py": "def llamar(): pass\n",
        "scripts/intermedio_puente.py": "import rust_puente\n",
        "scripts/tests/__init__.py": "",
        "scripts/tests/test_cadena.py": "import intermedio\n",
        "scripts/tests/test_directo.py": "import mod_cambiado\n",
        "scripts/tests/test_sin_cadena.py": "import unittest\n",
        # GATE-SELECCION-PUENTE: un diff Rust solo alcanza tests de integración
        # (el unitario usa el doble del puente).
        "scripts/tests/test_puente.py": (
            "import intermedio_puente\nfrom integracion import integracion\n\n"
            "@integracion\nclass T: pass\n"),
    }

    def _git(self, project, *args):
        if args[0] == "diff":
            return self.differencia + "\n"
        if args[0] == "ls-tree":
            return "\n".join(self.ARBOL) + "\n"
        if args[0] == "show":
            return self.ARBOL[args[1].split(":", 1)[1]]
        raise AssertionError(f"git inesperado: {args!r}")

    def seleccion(self, *cambiados):
        from core import receipt_contract as contrato

        self.differencia = "\n".join(cambiados)
        # Sin `cat-file`: el doble solo sirve `show`, como en SeleccionLeeFuentesTest.
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate._seleccion, "_lote_cat_file",
                          side_effect=ValueError("git doble: sin cat-file")), \
             patch.object(contrato, "compartidos", return_value=set()):
            modulos, motivo = dw_gate._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        return modulos

    def test_solo_el_importador_directo_entra(self):
        modulos = self.seleccion("scripts/mod_cambiado.py")
        self.assertNotIn("test_cadena", modulos)  # test → intermedio → cambiado: lo cubre el merge
        self.assertIn("test_directo", modulos)

    def test_test_sin_cadena_no_entra(self):
        modulos = self.seleccion("scripts/mod_cambiado.py")
        self.assertNotIn("test_sin_cadena", modulos)
        self.assertNotIn("test_puente", modulos)

    def test_diff_de_crates_entra_al_test_que_alcanza_rust_puente(self):
        modulos = self.seleccion("crates/relay-core/src/lib.rs")
        self.assertIn("test_puente", modulos)
        self.assertNotIn("test_cadena", modulos)
        self.assertNotIn("test_sin_cadena", modulos)

    def test_diff_ajeno_no_entra_a_nadie(self):
        self.assertEqual(self.seleccion("docs/readme.md"), [])


if __name__ == "__main__":
    unittest.main()
