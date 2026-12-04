"""GATE-SELECCION-PUENTE: un diff Rust solo marca la integración que llega al binario.

En un test unitario el puente no lanza el binario (doble común de
scripts/tests), así que un diff en `crates/` solo puede romper un test marcado
`@integracion` que alcanza `rust_puente` o `binario_relay`. Sin lista de
crates: `relay-avisos` (otro camino) y `relay-core` cuentan igual.

Todo con `git` doble y árbol en memoria: sin suite, sin red, sin procesos.
"""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

AQUI = Path(__file__).resolve().parent
sys.path.insert(0, str(AQUI.parent))
from gate import runner as dw_gate  # noqa: E402


class SeleccionPuenteTest(unittest.TestCase):
    """`_modulos_afectados` sobre un árbol falso servido por `git` doble."""

    ARBOL = {
        "scripts/mod_cambiado.py": "VALOR = 1\n",
        "scripts/core/rust_puente.py": "def llamar(): pass\n",
        "scripts/intermedio_puente.py": "import rust_puente\n",
        "scripts/tests/__init__.py": "",
        "scripts/tests/test_puente.py": "import intermedio_puente\n",
        "scripts/tests/test_puente_real.py": (
            "import intermedio_puente\nfrom integracion import integracion\n\n"
            "@integracion\nclass T: pass\n"),
        "scripts/tests/test_binario.py": (
            "import binario_relay\nfrom integracion import integracion\n\n"
            "class T:\n    @integracion\n    def test_x(self): pass\n"),
        "scripts/tests/binario_relay.py": "",
        "scripts/tests/test_sin_cadena.py": "import unittest\n",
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
        # Sin `cat-file`: el doble solo sirve `show`, como en SeleccionTest.
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate._seleccion, "_lote_cat_file",
                          side_effect=ValueError("git doble: sin cat-file")), \
             patch.object(contrato, "compartidos", return_value=set()):
            modulos, motivo = dw_gate._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        return modulos

    def test_diff_en_cualquier_crate_marca_la_integracion_que_llega_al_binario(self):
        for crate in ("relay-avisos", "relay-core", "relay-gate"):
            with self.subTest(crate=crate):
                modulos = self.seleccion(f"crates/{crate}/src/lib.rs")
                self.assertIn("test_puente_real", modulos)
                self.assertIn("test_binario", modulos)

    def test_diff_en_crate_no_marca_al_unitario_que_usa_el_doble(self):
        modulos = self.seleccion("crates/relay-avisos/src/lib.rs")
        self.assertNotIn("test_puente", modulos)
        self.assertNotIn("test_sin_cadena", modulos)


if __name__ == "__main__":
    unittest.main()
