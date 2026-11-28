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

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
from worktree_fixture import lento, revisar_ok  # noqa: E402
from dw import cierre as dw_cierre, entrega as dw_entrega, lineas as dw_lineas  # noqa: E402
from dw import nucleo as dw_nucleo, preview as dw_preview  # noqa: E402


@lento('merge de línea con git y worktrees reales: el cierre depende del head firmado de la PR')
@salta_en_rapido
class LineaCierrePorPrHeadTest(DevWorktreeFixture, unittest.TestCase):
    def _escenario(self, *, con_vivo=True):
        """T-1 integrada, PR registrada con H, main avanza y la línea se sincroniza."""
        dw_lineas.open_line(str(self.root), "urgencias", "PM-test", str(self.project))
        e1 = self.launch("LECTURA-INICIAL--PM-test--001", linea="urgencias")
        dw_entrega.deliver(str(self.root), e1["id"], self.commit(e1, "inicial"), e1["directory"])
        dw_lineas.integrate(str(self.root), e1["id"], str(self.database))
        head = self.git("rev-parse", "pm/urgencias")
        revisar_ok(str(self.root), e1['id'], head)
        self.register_pr(e1, head, pr=1, branch="pm/urgencias", linea=True)
        dw_preview.register_preview(str(self.root), e1["id"], 1, None, None, None, None)

        # PR 513: main avanza DESPUÉS de registrar el head de la PR.
        (self.project / "avance.txt").write_text("main avanzó tras registrar la PR\n")
        self.git("add", "avance.txt")
        self.git("commit", "-qm", "Avance de main tras registrar la PR")
        self.git("push", "-q", "origin", "main")

        if con_vivo:
            # `prepare` ve origin/main adelantado y sincroniza la línea: la punta ya no es H.
            e2 = self.launch("LECTURA-ACOTADA--PM-test--002", linea="urgencias")
        else:
            dw_lineas.sync_line(str(self.root), "urgencias")
            e2 = None
        punta = self.git("rev-parse", "pm/urgencias")
        self.assertNotEqual(punta, head)
        return e1, e2, head, punta

    def _mergear_head(self, head):
        """GitHub mergea el head firmado H; la punta de la rama ya no es H."""
        merges = []

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                self.assertEqual(args[-3:], ("--merge", "--match-head-commit", head))
                self.git("merge", "-q", "--no-ff", "-m", "Merge PR línea", head)
                self.pr_state = "merged"  # GitHub ya no la ve abierta al integrar T-2
                merges.append(args)
                return ""
            return json.dumps({"state": "MERGED" if merges else "OPEN",
                               "mergeCommit": {"oid": self.git("rev-parse", "main")} if merges else None})

        self.gh_extra = gh_extra
        with patch.object(dw_cierre, "sync_main"):
            return dw_cierre.mergear(str(self.root), None, 1, str(self.database)), merges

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
        resultado, merges = self._mergear_head(head)
        sha = self._sha("main")

        self.assertEqual(len(merges), 1)
        self._assert_caso_reproducido(head, punta, sha)
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertEqual(resultado["vivos"], [e2["id"]])
        self.assertNotIn("closed", resultado)
        self._assert_linea_abierta(e1, [e2["id"]])
        self.assertFalse(dw_nucleo.receipt(str(self.root), e2["id"]).exists())

        # El pedido vivo se entrega y su integración entra en la línea abierta.
        entrega, entrega_sha = self._entregar_vivo(e2)
        self.assertEqual(entrega["status"], "delivered")
        integrado = dw_lineas.integrate(str(self.root), e2["id"], str(self.database))
        self.assertEqual(integrado["linea_integrada"], self._sha("pm/urgencias"))

    def test_cerrar_linea_a_mano_usa_el_pr_head_del_recibo(self):
        e1, e2, head, punta = self._escenario(con_vivo=True)
        sha = self._merge_a_mano(head)
        self._assert_caso_reproducido(head, punta, sha)

        # `dev_worktree.py cerrar --linea` llama a close_line sin pr_head.
        resultado = dw_lineas.close_line(str(self.root), "urgencias", sha, str(self.database),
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

        resultado = dw_lineas.close_line(str(self.root), "urgencias", sha, str(self.database),
                                         synchronize=True)
        self.assertNotIn("closed", resultado)
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertEqual(resultado["vivos"], [])
        self._assert_linea_abierta(e1, [])


if __name__ == "__main__":
    unittest.main()
