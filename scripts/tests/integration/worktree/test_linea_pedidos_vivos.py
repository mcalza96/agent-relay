"""Candado LINEA-PEDIDOS-VIVOS (decisión del dueño 2026-11-26 09:3x):
«mergear respeta pedidos vivos» (se descarta que `entregar` reabra la línea).

Escenario de la incidencia M-704: un pedido se lanza en la línea, se mergea la
PR de la línea y después el dev entrega ese pedido. Rojo sin el fix: `mergear`
cierra la línea entera y `entregar` rechaza con «la línea ... está cerrada».
Verde con el fix: `mergear` cierra solo lo que la PR integró, deja la línea
abierta con el pedido vivo posterior al head, avisa al PM y la entrega entra.

Git y GitHub reales contra el fixture (no procesos): el merge lo hace el doble
de `gh pr merge` con `git merge --no-ff`, igual que en `test_dev_worktree.py`.
"""
import json
import os
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

from integracion import salta_en_rapido

from dw_fixture import DevWorktreeFixture, abrir_linea, integrar_pedido  # noqa: E402
from worktree_fixture import lento, revisar_ok  # noqa: E402
from worktree import close as dw_cierre; from worktree import delivery as dw_entrega; from worktree import lines as dw_lineas; from worktree import state as dw_nucleo  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402


@lento('merge de línea con git y worktrees reales: el cierre depende del head de la PR')
@salta_en_rapido
class LineaPedidosVivosTest(DevWorktreeFixture, unittest.TestCase):
    prefijo = DevWorktreeFixture.prefijo

    def _escenario(self, con_vivo=True):
        """Línea urgencias con T-1 integrado en la PR y T-2 vivo lanzado después."""
        def construir(caso):
            abrir_linea(str(caso.root), "urgencias", "PM-test", str(caso.project))
            e1 = caso.launch("LECTURA-INICIAL--PM-test--001", linea="urgencias")
            sha_inicial = caso.commit(e1, "inicial")
            dw_entrega.deliver(str(caso.root), e1["id"], sha_inicial, e1["directory"])
            integrar_pedido(caso.root, e1["id"], caso.database, caso.project)
            e2 = caso.launch("LECTURA-ACOTADA--PM-test--002", linea="urgencias") if con_vivo else None
            head = caso.git("rev-parse", "pm/urgencias")
            revisar_ok(str(caso.root), e1['id'], head)
            caso.register_pr(e1, head, pr=1, branch="pm/urgencias", linea=True)
            from worktree import register as dw_registro
            dw_registro.registrar_sin_preview(str(caso.root), e1["id"], 1)
            extra = {"pr": (1, head, "pm/urgencias"), "e2": e2}
            if e2 is not None:
                extra["sesiones"] = [e2["session"]]
            return e1, head, extra
        e1, head, extra = self.prefijo(("pedidos-vivos", con_vivo), construir)
        return e1, extra["e2"], head

    def _entregar_vivo(self, entry):
        """El dev termina el pedido vivo y lo entrega (git del fixture, fuera del test)."""
        (Path(entry["directory"]) / "acotada.txt").write_text("hecho por el dev\n")
        self.git("add", "acotada.txt", repo=entry["directory"])
        self.git("commit", "-qm", "Entrega del pedido vivo", repo=entry["directory"])
        sha = self.git("rev-parse", "HEAD", repo=entry["directory"])
        return dw_entrega.deliver(str(self.root), entry["id"], sha, entry["directory"]), sha

    def _mergear(self, head):
        return self.mergear_por_fila(head)

    def test_merge_no_cierra_linea_con_pedido_vivo_y_la_entrega_entra(self):
        e1, e2, head = self._escenario(con_vivo=True)
        resultado = self._mergear(head)

        # Lo que la PR integró se cierra; el pedido vivo lanzado después, no.
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertEqual(resultado["vivos"], [e2["id"]])
        self.assertNotIn("closed", resultado)  # sin retiro físico de la línea
        registro = json.loads((self.root / ".lineas" / "urgencias.json").read_text())
        self.assertEqual(registro["vivos"], [e2["id"]])
        self.assertFalse(dw_nucleo.receipt(str(self.root), e2["id"]).exists())
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e1["id"]).read_text())["status"],
                         "closed")
        avisos = inbox.messages(str(self.root), "PM-test")
        self.assertTrue(any("queda abierta con pedidos vivos" in a.text for a in avisos), avisos)
        self.assertTrue(any("LECTURA-ACOTADA" in a.text for a in avisos), avisos)

        # El dev termina y entrega: con la línea abierta, la entrega entra.
        entrega, sha2 = self._entregar_vivo(e2)
        self.assertEqual(entrega["status"], "delivered")
        self.assertEqual(entrega["commit"], sha2)

    def test_merge_sin_pedidos_vivos_cierra_la_linea_como_antes(self):
        e1, e2, head = self._escenario(con_vivo=False)
        resultado = self._mergear(head)

        self.assertIsNone(e2)
        self.assertIn("closed", resultado)
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertNotIn("vivos", resultado)
        registro = json.loads((self.root / ".lineas" / "urgencias.json").read_text())
        self.assertEqual(registro["closed"], resultado["closed"])
        self.assertFalse(Path(registro["directory"]).exists())


if __name__ == "__main__":
    unittest.main()
