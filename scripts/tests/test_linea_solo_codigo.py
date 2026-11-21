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

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
from dw import entrega as dw_entrega, lineas as dw_lineas, nucleo as dw_nucleo  # noqa: E402


@salta_en_rapido
class LineaSoloCodigoTest(DevWorktreeFixture, unittest.TestCase):
    def test_commit_directo_se_rechaza_y_no_muta_recibos(self):
        ln = dw_lineas.open_line(str(self.root), "repost", "PM-test", str(self.project))
        e1 = self.launch("T-1--PM-test--001", linea="repost")
        dw_entrega.deliver(str(self.root), e1["id"], self.commit(e1, "uno"), e1["directory"])
        dw_lineas.integrate(str(self.root), e1["id"], str(self.database))
        e2 = self.launch("T-2--PM-test--002", linea="repost")
        dw_entrega.deliver(str(self.root), e2["id"], self.commit(e2, "dos"), e2["directory"])
        dw_lineas.integrate(str(self.root), e2["id"], str(self.database))
        (Path(ln["directory"]) / "directo.txt").write_text("a mano\n")
        self.git("add", "directo.txt", repo=ln["directory"])
        self.git("commit", "-qm", "arreglo directo a mano", repo=ln["directory"])
        head = self.git("rev-parse", "pm/repost")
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
        dw_lineas.open_line(str(self.root), "repost", "PM-test", str(self.project))
        e1 = self.launch("T-1--PM-test--001", linea="repost")
        dw_entrega.deliver(str(self.root), e1["id"], self.commit(e1, "uno"), e1["directory"])
        dw_lineas.integrate(str(self.root), e1["id"], str(self.database))
        # Pausa y retoma: Revierte integra + Reintegra también pasan.
        dw_lineas._revertir_integra(str(self.root), dw_nucleo._entry(str(self.root), e1["id"]), "en pausa")
        dw_lineas.integrate(str(self.root), e1["id"], str(self.database))
        # Main avanza y la línea sincroniza: Sincroniza también pasa.
        (self.project / "ajeno.txt").write_text("ajeno\n")
        self.git("add", "ajeno.txt")
        self.git("commit", "-qm", "main avanza")
        self.git("push", "-q", "origin", "main")
        dw_lineas.sync_line(str(self.root), "repost")
        head = self.git("rev-parse", "pm/repost")
        data = self.register_pr(e1, head, pr=1, branch="pm/repost", linea=True)
        self.assertEqual(data["pr_head"], head)
        sujetos = self.git("log", "--first-parent", "--format=%s",
                           f"{e1['base']}..{head}", repo=str(self.project)).splitlines()
        self.assertTrue(sujetos)
        for sujeto in sujetos:
            self.assertTrue(sujeto.startswith(("Integra ", "Reintegra ", "Sincroniza ",
                                               "Revierte integra ")), sujeto)


if __name__ == "__main__":
    unittest.main()
