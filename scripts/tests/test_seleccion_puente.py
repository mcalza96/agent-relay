"""GATE-SELECCION-PUENTE: un diff en un crate fuera del puente no marca todo.

El puente Python→Rust solo cubre `pedido transicionar`
(`worktree/transition.py` → `rust_puente.llamar` → `relay pedido
transicionar` → `relay-cli/cmd/pedido*.rs` → `relay-core` + `relay-log`).
`relay-avisos` (buzones/outbox de motor/harness) no está en ese camino:
un diff solo ahí no selecciona a los alcanzadores de `rust_puente`
(hub vía `transition.py`, ~4.500 tests por entrega). Un diff en
`relay-core` sí los selecciona (recall del puente intacto).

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

    def test_diff_en_relay_avisos_no_entra_al_que_alcanza_rust_puente(self):
        modulos = self.seleccion("crates/relay-avisos/src/lib.rs")
        self.assertNotIn("test_puente", modulos)
        self.assertNotIn("test_sin_cadena", modulos)

    def test_diff_en_relay_core_entra_al_que_alcanza_rust_puente(self):
        modulos = self.seleccion("crates/relay-core/src/lib.rs")
        self.assertIn("test_puente", modulos)
        self.assertNotIn("test_sin_cadena", modulos)


if __name__ == "__main__":
    unittest.main()
