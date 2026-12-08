"""Candado LINEA-SOLO-CODIGO (dueño vía claude M-697 punto 3, PO M-73): en
`registrar-pr --linea` se rechaza todo commit del rango que no sea integrar
(`Integra ... en pm/...`), sincronizar (`Sincroniza pm/... con main ...`) o un
revert del código (`Revierte integra ...`). El candado no va en el guard: rojo
aquí, verde en línea limpia, sin mutar recibos al rechazar.
"""
import json
import os
import sys
import unittest
from integracion import salta_en_rapido
from pathlib import Path

from dw_fixture import DevWorktreeFixture, integrar_pedido  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree import delivery as dw_entrega; from worktree import close as _lc_cierre; from worktree import delivery as _lc_entrega; from worktree import state as dw_nucleo  # noqa: E402


@salta_en_rapido
@lento('git real del fixture para commits de línea y registro de PR')
class LineaSoloCodigoTest(DevWorktreeFixture, unittest.TestCase):
    prefijo = DevWorktreeFixture.prefijo
    prefijo_linea = DevWorktreeFixture.prefijo_linea

    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)

    def test_commit_directo_se_rechaza_y_no_muta_recibos(self):
        ln, e1, _ = self.prefijo_linea("repost", "uno", "T-1--PM-test--001", integrar=False)
        integrar_pedido(self.root, e1["id"], self.database, self.project)
        e2 = self.launch("T-2--PM-test--002", linea="repost")
        dw_entrega.deliver(str(self.root), e2["id"], self.commit(e2, "dos"), e2["directory"])
        integrar_pedido(self.root, e2["id"], self.database, self.project)
        (Path(ln["directory"]) / "directo.txt").write_text("a mano\n")
        self.git_fixture("add", "directo.txt", repo=ln["directory"])
        self.git_fixture("commit", "-qm", "arreglo directo a mano", repo=ln["directory"])
        head = self.git_fixture("rev-parse", "pm/repost")
        recibos = {e["id"]: dw_nucleo.receipt(str(self.root), e["id"]).read_bytes() for e in (e1, e2)}
        with self.assertRaises(ValueError) as ctx:
            self.register_pr(e1, head, pr=1, branch="pm/repost", linea=True)
        mensaje = str(ctx.exception)
        self.assertIn(head[:12], mensaje)
        self.assertIn("arreglo directo a mano", mensaje)
        self.assertIn("registrar-pr --linea repost", mensaje)
        for pedido, antes in recibos.items():
            self.assertEqual(dw_nucleo.receipt(str(self.root), pedido).read_bytes(), antes)
        self.assertFalse((self.base / "gate.log").exists())

    def test_linea_limpia_registra_pr(self):
        _, e1, _ = self.prefijo_linea("repost", "uno", "T-1--PM-test--001", integrar=False)
        integrar_pedido(self.root, e1["id"], self.database, self.project)
        # Pausa y retoma: Revierte integra + Reintegra también pasan.
        _lc_cierre.revertir_integra(str(self.root), dw_nucleo._entry(str(self.root), e1["id"]), "en pausa")
        integrar_pedido(self.root, e1["id"], self.database, self.project)
        # Main avanza y la línea sincroniza: Sincroniza también pasa.
        (self.project / "ajeno.txt").write_text("ajeno\n")
        self.git_fixture("add", "ajeno.txt")
        self.git_fixture("commit", "-qm", "main avanza")
        self.git_fixture("push", "-q", "origin", "main")
        _lc_entrega.sync_line(str(self.root), "repost")
        head = self.git_fixture("rev-parse", "pm/repost")
        data = self.register_pr(e1, head, pr=1, branch="pm/repost", linea=True)
        self.assertEqual(data["pr_head"], head)
        sujetos = self.git_fixture("log", "--first-parent", "--format=%s",
                           f"{e1['base']}..{head}", repo=str(self.project)).splitlines()
        self.assertTrue(sujetos)
        for sujeto in sujetos:
            self.assertTrue(sujeto.startswith(("Integra ", "Reintegra ", "Sincroniza ",
                                               "Revierte integra ")), sujeto)


if __name__ == "__main__":
    unittest.main()
