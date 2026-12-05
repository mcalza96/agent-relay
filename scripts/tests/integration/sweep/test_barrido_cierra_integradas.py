"""The sweep closes integrated-or-superseded deliveries with a dead dev.

Through `worktree.close`; a live dev or unintegrated delivery stays kept.
The close also removes the Rust build cache.
"""
import json
import unittest
from pathlib import Path
from unittest.mock import patch

from integracion import salta_en_rapido
from worktree_fixture import lento
import dw_fixture as fixtures
import sweep.stale_worktrees as sw
import wakeup.wake_loop as wake_nucleo
from worktree import delivery as dw_entrega
from worktree import state as dw_nucleo


@salta_en_rapido
@lento('real git worktrees and branches: the sweep removes them')
class BarridoCierraIntegradasTest(fixtures.DevWorktreeFixture,
                                  fixtures.DevWorktreeHelpers, unittest.TestCase):
    def _pedido(self, request, integrar=False, superada=False):
        e = self.launch(request)
        sha = self.commit(e, request)
        if superada:
            recibo = {k: e[k] for k in ("id", "project", "branch", "base",
                                        "gestion", "directory", "session")}
            recibo.update(commit=sha, status="superseded",
                          superseded_by="T-X--PM-test--002")
            dw_nucleo.receipt(str(self.root), e["id"]).write_text(json.dumps(recibo))
        else:
            dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        if integrar:
            self.integrate(e)
        return e, sha

    def _barrer(self, muertas):
        def vida(entry, _root):
            return "terminal" if entry.get("id") in muertas else "vivo"
        with patch.object(wake_nucleo, "estado_pedido", side_effect=vida):
            return sw.reap(str(self.project), "main", set(), older=0)

    def test_cerrar_retira_target(self):
        e, _sha = self._pedido("T-C--PM-test--001", integrar=True)
        objetivo = Path(e["directory"]) / "target" / "debug"
        objetivo.mkdir(parents=True)
        (objetivo / "app").write_text("x" * 64)
        try:
            cerrado = self.close(e)
        except ValueError as exc:  # without the fix target/ blocks the close
            self.fail(f"close rejected the build cache: {exc}")
        self.assertEqual(cerrado["status"], "closed")
        self.assertFalse(objetivo.exists())
        self.assertFalse(Path(e["directory"]).exists())

    def test_barrido_cierra_integrada_con_dev_muerto(self):
        e, _sha = self._pedido("T-M--PM-test--001", integrar=True)
        objetivo = Path(e["directory"]) / "target" / "debug"
        objetivo.mkdir(parents=True)
        (objetivo / "app").write_text("x" * 64)
        vivo, _ = self._pedido("T-V--PM-test--001", integrar=True)
        lineas = "\n".join(self._barrer({e["id"]}))
        self.assertIn("closed", lineas, lineas)
        self.assertFalse(Path(e["directory"]).exists(), lineas)
        self.assertFalse((Path(e["directory"]) / "target").exists(), lineas)
        self.assertTrue(Path(vivo["directory"]).exists(), lineas)
        self.assertIn("kept", lineas, lineas)

    def test_barrido_descarta_superada_y_conserva_no_integrada(self):
        e, _sha = self._pedido("T-S--PM-test--001", superada=True)
        objetivo = Path(e["directory"]) / "target" / "debug"
        objetivo.mkdir(parents=True)
        (objetivo / "app").write_text("x" * 64)
        f, _ = self._pedido("T-N--PM-test--001")
        lineas = "\n".join(self._barrer({e["id"], f["id"]}))
        self.assertIn("discarded", lineas, lineas)
        self.assertFalse(Path(e["directory"]).exists(), lineas)
        self.assertFalse(objetivo.exists(), lineas)
        self.assertTrue(Path(f["directory"]).exists(), lineas)


if __name__ == "__main__":
    unittest.main()
