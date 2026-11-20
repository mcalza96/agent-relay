"""Candados COLA-LINEA: el PR de línea también entra por la cola de merge.

El PR de la línea (`_mergear_linea`) atrasado sin conflicto entra gateado: merge
de main en rama temporal, gate sobre ese árbol, push a `pm/<línea>` (el worktree
de la línea queda en lo empujado) y merge con `--match-head-commit`. Con
conflicto no toca main ni la línea y devuelve al PM. Tras el merge `close_line`
cierra por ascendencia.
"""
import json
import os
import sys
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
import dev_worktree as dw  # noqa: E402


@salta_en_rapido
class ColaLineaTest(DevWorktreeFixture, unittest.TestCase):
    def abrir_con_dos(self, name="repost"):
        """Línea con dos pedidos entregados e integrados. Devuelve (ln, e1, e2)."""
        ln = dw.open_line(str(self.root), name, "PM-test", str(self.project))
        e1 = self.launch("T-1--PM-test--001", linea=name)
        dw.deliver(str(self.root), e1["id"], self.commit(e1, "uno"), e1["directory"])
        dw.integrate(str(self.root), e1["id"], str(self.database))
        e2 = self.launch("T-2--PM-test--002", linea=name)
        dw.deliver(str(self.root), e2["id"], self.commit(e2, "dos"), e2["directory"])
        dw.integrate(str(self.root), e2["id"], str(self.database))
        return ln, e1, e2

    def registrar_linea(self, ln, pedidos, pr=1):
        """Un solo PR sobre la rama de la línea + preview por pedido."""
        head = self.git("rev-parse", ln["branch"])
        for e in pedidos:
            self.register_pr(e, head, pr=pr, branch=ln["branch"], linea=True)
            dw.register_preview(str(self.root), e["id"], pr, None, None, None, None)
        return head

    def mergea_linea(self, head, ln, pr=1):
        """mergear de línea con la rama del PR subida a origin y merge simulado.

        El merge simulado fusiona el head que --match-head-commit trae (la fusión
        empujada por la cola), como GitHub: main queda en ese árbol. Captura el
        estado del worktree de la línea en el momento del merge.
        """
        self.git("push", "-q", "origin", ln["branch"])
        self.pr_number, self.pr_sha, self.pr_branch = pr, head, ln["branch"]
        merges = []

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                self.match = args[-2:]
                self.visto_en_merge = {
                    "worktree": self.git("rev-parse", "HEAD", repo=ln["directory"]),
                    "rama": self.git("rev-parse", ln["branch"]),
                    "origen_rama": self.git("rev-parse", f"origin/{ln['branch']}"),
                }
                self.git("merge", "-q", "--ff-only", args[-1])
                merges.append(args)
                return ""
            return json.dumps({"state": "MERGED" if merges else "OPEN",
                               "mergeCommit": {"oid": self.git("rev-parse", "main")}
                               if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw, "sync_main"), \
                patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")}):
            result = dw.mergear(str(self.root), None, pr, str(self.database))
        return result, merges

    def test_linea_atrasada_sin_conflicto_entra_gateada(self):
        ln, e1, e2 = self.abrir_con_dos()
        head = self.registrar_linea(ln, (e1, e2))
        (self.project / "ajeno.txt").write_text("ajeno\n")
        self.git("add", "ajeno.txt")
        self.git("commit", "-qm", "main avanza")
        self.git("push", "-q", "origin", "main")
        result, merges = self.mergea_linea(head, ln)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(len(merges), 1)
        fusionado = self.match[1]
        self.assertEqual(self.match[0], "--match-head-commit")
        self.assertNotEqual(fusionado, head)  # hubo fusión real, no fast-forward del head viejo
        self.assertEqual(self.git("rev-parse", "main"), fusionado)  # main quedó en lo probado
        self.assertEqual(self.git("rev-parse", f"origin/{ln['branch']}"), fusionado)  # se empujó a pm/*
        self.assertEqual(self.visto_en_merge["worktree"], fusionado)  # el worktree quedó en lo empujado
        self.assertEqual(self.visto_en_merge["rama"], fusionado)
        corridas = (self.base / "gate.log").read_text().split()
        self.assertEqual(corridas, [head, fusionado])  # registrar-pr gateó el head; la cola, el fusionado
        self.assertEqual(self.git("branch", "--list", "scrum-cola-*"), "")  # temporal retirada

    def test_linea_con_conflicto_no_toca_main_ni_linea(self):
        ln, e1, e2 = self.abrir_con_dos()
        head = self.registrar_linea(ln, (e1, e2))
        (self.project / "resultado.txt").write_text("main\n")
        self.git("add", "resultado.txt")
        self.git("commit", "-qm", "main toca lo mismo")
        self.git("push", "-q", "origin", "main")
        main_antes = self.git("rev-parse", "main")
        self.git("push", "-q", "origin", ln["branch"])
        self.pr_number, self.pr_sha, self.pr_branch = 1, head, ln["branch"]
        merges = []
        self.gh_extra = lambda *args: (merges.append(args), "")[1] if args[:2] == ("pr", "merge") \
            else json.dumps({"state": "MERGED" if merges else "OPEN",
                             "mergeCommit": {"oid": self.git("rev-parse", "main")} if merges else None})
        with patch.object(dw, "sync_main"), \
                patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")}):
            with self.assertRaisesRegex(ValueError, "conflictos de texto") as ctx:
                dw.mergear(str(self.root), None, 1, str(self.database))
        self.assertIn("linea sincronizar", str(ctx.exception))
        self.assertEqual(merges, [])
        self.assertEqual(self.git("rev-parse", "main"), main_antes)
        self.assertEqual(self.git("rev-parse", ln["branch"]), head)
        self.assertEqual(self.git("rev-parse", f"origin/{ln['branch']}"), head)
        self.assertEqual(self.git("rev-parse", "HEAD", repo=ln["directory"]), head)
        self.assertEqual(self.git("branch", "--list", "scrum-cola-*"), "")
        self.assertEqual(dw.line(str(self.root), "repost")["status"], "open")  # la línea sigue abierta
        for e in (e1, e2):
            self.assertEqual(json.loads(dw.receipt(str(self.root), e["id"]).read_text())["status"], "delivered")

    def test_tras_el_merge_por_cola_close_line_cierra(self):
        ln, e1, e2 = self.abrir_con_dos()
        head = self.registrar_linea(ln, (e1, e2))
        (self.project / "ajeno.txt").write_text("ajeno\n")
        self.git("add", "ajeno.txt")
        self.git("commit", "-qm", "main avanza")
        self.git("push", "-q", "origin", "main")
        result, merges = self.mergea_linea(head, ln)
        self.assertEqual(len(merges), 1)
        fusionado = self.match[1]
        sha = self.git("rev-parse", "main")
        self.git("merge-base", "--is-ancestor", fusionado, sha)  # la línea quedó contenida por ascendencia
        self.assertEqual(result["cerrados"], [e1["id"], e2["id"]])
        self.assertEqual(result["sin_integrar"], [])
        self.assertEqual(result["status"], "closed")
        for e in (e1, e2):
            self.assertEqual(json.loads(dw.receipt(str(self.root), e["id"]).read_text())["status"], "closed")
            self.assertFalse(Path(e["directory"]).exists())
        self.assertFalse(Path(ln["directory"]).exists())
        self.assertEqual(self.git("branch", "--list", ln["branch"]), "")
        with self.assertRaisesRegex(ValueError, "cerrada"):
            self.launch("T-3--PM-test--003", linea="repost")


if __name__ == "__main__":
    unittest.main()
