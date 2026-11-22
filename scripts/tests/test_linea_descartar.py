"""Candados de aceptación para descartar y reabrir líneas."""
import json
import sys
from pathlib import Path
from unittest.mock import patch
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from integracion import integracion
from test_dev_worktree import DevWorktreeFixture
from dw import lineas as dw_lineas, nucleo as dw_nucleo
import dev_worktree
import pr_watch


@integracion
class LineaDescartarTest(unittest.TestCase):
    setUp, tearDown = DevWorktreeFixture.setUp, DevWorktreeFixture.tearDown
    gh, git, launch, commit = DevWorktreeFixture.gh, DevWorktreeFixture.git, DevWorktreeFixture.launch, DevWorktreeFixture.commit

    def abrir(self):
        return dw_lineas.open_line(str(self.root), "repost", "PM-test", str(self.project))

    def entrega_integrada(self):
        entry = self.launch("T-1--PM-test--001", linea="repost")
        sha = self.commit(entry, "entrega uno")
        from dw import entrega
        entrega.deliver(str(self.root), entry["id"], sha, entry["directory"])
        dw_lineas.integrate(str(self.root), entry["id"], str(self.database))
        return entry

    def gh_descartar(self, calls, state="open"):
        def gh(repo, *args):
            calls.append(args)
            if args == ("api", "repos/owner/app/pulls/7"):
                return json.dumps({"state": state, "merged": False})
            return "{}"
        return patch.object(pr_watch, "_gh", side_effect=gh)

    def test_descartar_y_reabrir_mismo_nombre(self):
        line = self.abrir()
        calls = []
        with self.gh_descartar(calls):
            result = dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "línea inválida"])
        self.assertEqual(result, 0)
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual((saved["status"], saved["motivo"]), ("discarded", "línea inválida"))
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git("branch", "--list", "pm/repost"), "")
        self.assertTrue(any("branches/pm%2Frepost/rename" in str(call) for call in calls))
        reopened = self.abrir()
        self.assertEqual(reopened["status"], "open")

    def test_entregas_integradas_se_liberan_para_reintegrar_y_pr_se_cierra(self):
        self.abrir()
        entry = self.entrega_integrada()
        epic = Path(entry["gestion"]) / "epic-x"
        epic.mkdir(parents=True, exist_ok=True)
        (epic / "STATUS.md").write_text(
            "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n"
            "| T-1 test | ejecutable | — | in progress | dev | — | 2026-11-21 |\n")
        data_path = dw_nucleo.receipt(str(self.root), entry["id"])
        data = json.loads(data_path.read_text())
        data["pr"] = 7
        data_path.write_text(json.dumps(data))
        calls = []
        with self.gh_descartar(calls):
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "reiniciar"])
        released = json.loads(data_path.read_text())
        self.assertEqual(released["status"], "delivered")
        self.assertNotIn("linea_integrada", released)
        self.assertIn("| T-1 test | ejecutable | — | reported ", (epic / "STATUS.md").read_text())
        self.assertIn(("pr", "close", "7"), calls)
        reopened = self.abrir()
        self.assertEqual(dw_lineas.integrate(str(self.root), entry["id"], str(self.database))["linea_integrada"],
                         self.git("rev-parse", "pm/repost"))
        self.assertEqual(reopened["status"], "open")

    def test_rechazo_de_commit_directo_recomienda_descartar_sin_revertir(self):
        line = self.abrir()
        (Path(line["directory"]) / "directo.txt").write_text("commit directo\n")
        self.git("add", "directo.txt", repo=line["directory"])
        self.git("commit", "-qm", "commit manual", repo=line["directory"])
        with self.assertRaises(ValueError) as caught:
            from dw import registro
            registro._exigir_linea_solo_codigo(str(self.root), "repost")
        self.assertIn("linea descartar", str(caught.exception))
        self.assertNotIn("revierte el commit directo", str(caught.exception))
