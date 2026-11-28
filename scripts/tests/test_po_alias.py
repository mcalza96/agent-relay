"""PO-ALIAS: «PO» es el rol; un mensaje a «PO» llega al buzón que lo ocupa.

El 2026-11-26 el rol PO lo ocupaba `claude` ([roles.po] en la configuración),
pero pr_watch y los PMs escribían al buzón literal «PO»: 19 mensajes quedaron
sin leer en `PO.md` (9 encargos de cierre tras merge).
"""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import inbox  # noqa: E402


class PoAliasTest(unittest.TestCase):
    def _gestion(self, config: str | None) -> str:
        tmp = tempfile.mkdtemp()
        self.addCleanup(__import__("shutil").rmtree, tmp, True)
        if config is not None:
            os.makedirs(os.path.join(tmp, ".agent-relay"))
            with open(os.path.join(tmp, ".agent-relay", "proyecto.toml"), "w") as f:
                f.write(config)
        root = os.path.join(tmp, "inbox")
        os.makedirs(root)
        return root

    def test_a_po_llega_al_buzon_del_rol(self):
        root = self._gestion('[roles.po]\nbuzon = "claude"\n')
        mid = inbox.send(root, "PO", "PM-x", "[encargo] PR 1 registrada")
        self.assertFalse(os.path.exists(os.path.join(root, "PO.md")))
        self.assertEqual([m.id for m in inbox.messages(root, "claude")], [mid])
        self.assertEqual([m.id for m in inbox.messages(root, "PO")], [mid])

    def test_sin_configuracion_po_sigue_siendo_po(self):
        root = self._gestion(None)
        inbox.send(root, "PO", "PM-x", "[encargo] PR 1 registrada")
        self.assertTrue(os.path.exists(os.path.join(root, "PO.md")))


if __name__ == "__main__":
    unittest.main()
