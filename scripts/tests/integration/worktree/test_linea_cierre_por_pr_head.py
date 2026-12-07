"""Candado LINEA-CIERRE-POR-PR-HEAD (PR 459, PR 513, PR 221 de costos):
el cierre de la línea se decide por el `pr_head` del recibo, no por la punta
local de `pm/<linea>`, que un sync posterior al registro mueve legítimamente.

Tres casos sobre git y worktrees reales del fixture (igual que
`test_linea_pedidos_vivos.py`; el merge lo hace el doble de `gh pr merge`
con `git merge --no-ff` del HEAD FIRMADO, no de la punta actual):

1. `mergear`: T-1 se integra y se registra la PR con head H; main avanza y se
   lanza T-2, lo que sincroniza la línea (punta != H). Esperado: T-1 closed,
   T-2 vivo, línea abierta y `integrar` de T-2 entra tras entregarlo.
   Rojo sin el fix: «no está contenida en … por ascendencia».
2. Camino manual: el mismo estado, merge hecho fuera de `mergear` y después
   `close_line` sin `pr_head` (lo que hace `cerrar --linea`). Mismo resultado.
3. Decisión «A»: sin vivos y con la punta adelantada solo por un sync, T-1
   queda closed y la línea abierta; la rama no se borra.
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
from worktree import close as dw_cierre; from worktree import delivery as dw_entrega; from worktree import close as _lc_cierre; from worktree import delivery as _lc_entrega  # noqa: E402
from worktree import state as dw_nucleo; from worktree import register as dw_registro  # noqa: E402


@lento('merge de línea con git y worktrees reales: el cierre depende del head firmado de la PR')
@salta_en_rapido
class LineaCierrePorPrHeadTest(DevWorktreeFixture, unittest.TestCase):
    prefijo = DevWorktreeFixture.prefijo

    def _escenario(self, *, con_vivo=True):
        """T-1 integrada, PR registrada con H, main avanza y la línea se sincroniza."""
        def construir(caso):
            abrir_linea(str(caso.root), "urgencias", "PM-test", str(caso.project))
            e1 = caso.launch("LECTURA-INICIAL--PM-test--001", linea="urgencias")
            sha_inicial = caso.commit(e1, "inicial")
            dw_entrega.deliver(str(caso.root), e1["id"], sha_inicial, e1["directory"])
            integrar_pedido(caso.root, e1["id"], caso.database, caso.project)
            head = caso.git("rev-parse", "pm/urgencias")
            revisar_ok(str(caso.root), e1['id'], head)
            caso.register_pr(e1, head, pr=1, branch="pm/urgencias", linea=True)
            dw_registro.registrar_sin_preview(str(caso.root), e1["id"], 1)

            # PR 513: main avanza DESPUÉS de registrar el head de la PR.
            (caso.project / "avance.txt").write_text("main avanzó tras registrar la PR\n")
            caso.git("add", "avance.txt")
            caso.git("commit", "-qm", "Avance de main tras registrar la PR")
            caso.git("push", "-q", "origin", "main")

            if con_vivo:
                # `prepare` ve origin/main adelantado y sincroniza la línea: la punta ya no es H.
                e2 = caso.launch("LECTURA-ACOTADA--PM-test--002", linea="urgencias")
            else:
                _lc_entrega.sync_line(str(caso.root), "urgencias")
                e2 = None
            punta = caso.git("rev-parse", "pm/urgencias")
            assert punta != head
            extra = {"pr": (1, head, "pm/urgencias"), "e2": e2, "punta": punta}
            if e2 is not None:
                extra["sesiones"] = [e2["session"]]
            return e1, head, extra
        e1, head, extra = self.prefijo(("cierre-por-pr-head", con_vivo), construir)
        return e1, extra["e2"], head, extra["punta"]

    def _mergear_head(self, head):
        """La fila fusiona el head firmado H con main y empuja F; la punta de la rama ya no es H."""
        return self.mergear_por_fila(head)

    def _merge_a_mano(self, head):
        """Merge fuera de `mergear`, como el que precede a `cerrar --linea`."""
        self.git("merge", "-q", "--no-ff", "-m", "Merge PR línea", head)
        sha = self.git("rev-parse", "main")
        self.git("push", "-q", "origin", "main")
        return sha

    def _sha(self, ref, *, repo=None):
        return self.git("rev-parse", ref, repo=repo)

    def _entregar_vivo(self, entry):
        """El dev termina y entrega el pedido posterior al head de la PR."""
        (Path(entry["directory"]) / "acotada.txt").write_text("hecho por el dev\n")
        self.git("add", "acotada.txt", repo=entry["directory"])
        self.git("commit", "-qm", "Entrega del pedido vivo", repo=entry["directory"])
        sha = self._sha("HEAD", repo=entry["directory"])
        entrega = dw_entrega.deliver(str(self.root), entry["id"], sha, entry["directory"])
        return entrega, sha

    def _assert_caso_reproducido(self, head, punta, sha):
        self.assertTrue(dw_nucleo._ancestor(str(self.project), head, sha))
        self.assertFalse(dw_nucleo._ancestor(str(self.project), punta, sha))

    def _assert_linea_abierta(self, e1, vivos):
        registro = json.loads((self.root / ".lineas" / "urgencias.json").read_text())
        self.assertNotIn("closed", registro)
        self.assertEqual(registro["cerrados"], [e1["id"]])
        self.assertEqual(registro["vivos"], vivos)
        self.assertEqual(registro["sin_integrar"], [])
        self.git("rev-parse", "--verify", "pm/urgencias")  # la rama sigue ahí
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e1["id"]).read_text())["status"],
                         "closed")

    def test_mergear_cierra_por_pr_head_y_deja_vivo_el_pedido_posterior(self):
        e1, e2, head, punta = self._escenario(con_vivo=True)
        resultado = self._mergear_head(head)
        sha = self.main_remoto()

        self._assert_caso_reproducido(head, punta, sha)
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertEqual(resultado["vivos"], [e2["id"]])
        self.assertNotIn("closed", resultado)
        self._assert_linea_abierta(e1, [e2["id"]])
        self.assertFalse(dw_nucleo.receipt(str(self.root), e2["id"]).exists())

        # El pedido vivo se entrega y su integración entra en la línea abierta.
        entrega, entrega_sha = self._entregar_vivo(e2)
        self.assertEqual(entrega["status"], "delivered")
        integrado = integrar_pedido(self.root, e2["id"], self.database, self.project)
        self.assertEqual(integrado["linea_integrada"], self._sha("pm/urgencias"))

    def test_cerrar_linea_a_mano_usa_el_pr_head_del_recibo(self):
        e1, e2, head, punta = self._escenario(con_vivo=True)
        sha = self._merge_a_mano(head)
        self._assert_caso_reproducido(head, punta, sha)

        # `dev_worktree.py cerrar --linea` llama a close_line sin pr_head.
        resultado = _lc_cierre.close_line(str(self.root), "urgencias", sha,
                                         synchronize=True)
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertEqual(resultado["vivos"], [e2["id"]])
        self.assertNotIn("closed", resultado)
        self._assert_linea_abierta(e1, [e2["id"]])

    def test_punta_adelantada_solo_por_sync_no_retira_la_rama(self):
        e1, e2, head, punta = self._escenario(con_vivo=False)
        self.assertIsNone(e2)
        sha = self._merge_a_mano(head)
        self._assert_caso_reproducido(head, punta, sha)

        resultado = _lc_cierre.close_line(str(self.root), "urgencias", sha,
                                         synchronize=True)
        self.assertNotIn("closed", resultado)
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertEqual(resultado["vivos"], [])
        self._assert_linea_abierta(e1, [])


if __name__ == "__main__":
    unittest.main()
