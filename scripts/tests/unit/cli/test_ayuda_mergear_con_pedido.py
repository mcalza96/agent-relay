"""DOCS-RETOQUE-PO: la ayuda de `mergear --pr` no ofrece el retoque sin pedido.

Fija en documentación la vía real: todo PR entra con pedido de un PM, que lo
lanza, verifica y registra. Falla en main (la ayuda ofrecía «retoque del PO
hasta +150 líneas») y pasa con el texto corregido.
"""
import contextlib
import io
import unittest

from cli import dev_worktree


class AyudaMergearConPedidoTest(unittest.TestCase):
    def test_pr_no_ofrece_retoque_sin_pedido(self):
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            with self.assertRaises(SystemExit) as fin:
                dev_worktree.main(["mergear", "--help"])
        self.assertEqual(fin.exception.code, 0)
        ayuda = salida.getvalue()
        plano = " ".join(ayuda.split())
        self.assertIn("--pr", ayuda)
        self.assertNotIn("retoque del PO", plano)
        self.assertNotIn("150 líneas", plano)
        self.assertIn("pide el cambio a un PM", plano)


if __name__ == "__main__":
    unittest.main()
