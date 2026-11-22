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

    def gh_descartar(self, calls, state="open", refs=None):
        refs = {"pm/repost": self.git("rev-parse", "pm/repost")} if refs is None else refs
        def gh(repo, *args):
            calls.append(args)
            if args == ("api", "repos/owner/app/pulls/7"):
                return json.dumps({"state": state, "merged": False})
            if len(args) == 2 and args[0] == "api" and "/git/ref/heads/" in args[1]:
                key = args[1].split("/git/ref/heads/", 1)[1].replace("%2F", "/")
                if key not in refs:
                    raise ValueError("gh api: HTTP 404 Not Found")
                return json.dumps({"object": {"sha": refs[key]}})
            if args[:3] == ("api", "--method", "POST") and len(args) > 3 and "branches/" in args[3]:
                old = "pm/repost"
                new = next(arg.split("=", 1)[1] for arg in args if arg.startswith("new_name="))
                refs[new] = refs.pop(old)
                return "{}"
            if args[:3] == ("api", "--method", "PATCH"):
                refs["pm/repost"] = next(arg.split("=", 1)[1] for arg in args if arg.startswith("sha="))
                return "{}"
            return "{}"
        return patch.object(pr_watch, "_gh", side_effect=gh)

    def test_archiva_sha_local_exacto_si_remoto_quedo_atras(self):
        line = self.abrir()
        self.git("commit", "--allow-empty", "-qm", "commit local", repo=line["directory"])
        local_sha = self.git("rev-parse", "HEAD", repo=line["directory"])
        remote_sha = self.git("rev-parse", "main")
        calls = []
        with self.gh_descartar(calls, refs={"pm/repost": remote_sha}):
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "preservar"])
        self.assertEqual(self.git("rev-parse", "refs/heads/archive/pm/repost-" + local_sha[:8]), local_sha)
        self.assertNotEqual(remote_sha, local_sha)
        self.assertFalse(Path(line["directory"]).exists())
        self.assertTrue(any(call[:3] == ("api", "--method", "PATCH") for call in calls))

    def test_sin_remoto_archiva_solo_linea_con_commits_unicos(self):
        line = self.abrir()
        self.git("commit", "--allow-empty", "-qm", "solo local", repo=line["directory"])
        sha = self.git("rev-parse", "HEAD", repo=line["directory"])
        calls = []
        with self.gh_descartar(calls, refs={}):
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "local"])
        ref = "refs/heads/archive/pm/repost-" + sha[:8]
        self.assertEqual(self.git("rev-parse", ref), sha)
        self.assertEqual(json.loads((self.root / ".lineas/repost.json").read_text())["archivo_sha"], sha)
        self.assertFalse(any("branches/pm%2Frepost/rename" in str(call) for call in calls))

    def test_sin_remoto_linea_nueva_no_crea_archivo_ficticio(self):
        self.abrir()
        calls = []
        with self.gh_descartar(calls, refs={}):
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "vacía"])
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertIsNone(saved["archivada"])
        self.assertIsNone(saved["archivo_sha"])
        self.assertEqual(self.git("branch", "--list", "archive/pm/repost-*"), "")
        self.assertFalse(any("branches/pm%2Frepost/rename" in str(call) for call in calls))

    def test_reintento_reconoce_rename_remoto_y_completa_retiro_local(self):
        line = self.abrir()
        sha = self.git("rev-parse", "HEAD", repo=line["directory"])
        calls = []
        refs = {"pm/repost": sha}
        def gh(repo, *args):
            calls.append(args)
            if args[:2] == ("api", "repos/owner/app/pulls/7"):
                return json.dumps({"state": "closed", "merged": False})
            if len(args) == 2 and args[0] == "api" and "/git/ref/heads/" in args[1]:
                key = args[1].split("/git/ref/heads/", 1)[1].replace("%2F", "/")
                if key not in refs:
                    raise ValueError("gh api: HTTP 404 Not Found")
                return json.dumps({"object": {"sha": refs[key]}})
            if args[:3] == ("api", "--method", "POST"):
                new = next(arg.split("=", 1)[1] for arg in args if arg.startswith("new_name="))
                refs[new] = refs.pop("pm/repost")
                return "{}"
            return "{}"
        gh_patch = patch.object(pr_watch, "_gh", side_effect=gh)
        original_git = dw_lineas.git
        with gh_patch:
            def fail_remove(repo, *args):
                if args[:2] == ("worktree", "unlock"):
                    raise ValueError("fallo local simulado")
                return original_git(repo, *args)
            with patch.object(dw_lineas, "git", side_effect=fail_remove):
                with self.assertRaisesRegex(ValueError, "fallo local simulado"):
                    dw_lineas.discard_line(str(self.root), "repost", "reintento")
            self.assertTrue(Path(line["directory"]).exists())
            self.assertEqual(self.git("rev-parse", "pm/repost"), sha)
            dw_lineas.discard_line(str(self.root), "repost", "reintento")
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git("rev-parse", "refs/heads/archive/pm/repost-" + sha[:8]), sha)
        self.assertEqual(sum("/rename" in str(call) for call in calls), 1)

    def test_archivo_remoto_con_sha_distinto_aborta_y_conserva_linea(self):
        line = self.abrir()
        self.git("commit", "--allow-empty", "-qm", "commit para archivo", repo=line["directory"])
        sha = self.git("rev-parse", "HEAD", repo=line["directory"])
        other = self.git("rev-parse", "main")
        archive = "archive/pm/repost-" + sha[:8]
        calls = []
        def gh(repo, *args):
            calls.append(args)
            if args[:2] == ("api", "repos/owner/app/pulls/7"):
                return json.dumps({"state": "closed", "merged": False})
            if len(args) == 2 and args[0] == "api" and "/git/ref/heads/" in args[1]:
                ref = args[1].split("/git/ref/heads/", 1)[1].replace("%2F", "/")
                target = sha if ref == "pm/repost" else other
                return json.dumps({"object": {"sha": target}})
            return "{}"
        with patch.object(pr_watch, "_gh", side_effect=gh):
            with self.assertRaisesRegex(ValueError, "tiene otro SHA"):
                dw_lineas.discard_line(str(self.root), "repost", "colisión")
        self.assertTrue(Path(line["directory"]).exists())
        self.assertEqual(self.git("rev-parse", "pm/repost"), sha)
        self.assertEqual(json.loads((self.root / ".lineas/repost.json").read_text())["status"], "open")
        self.assertFalse(any("/rename" in str(call) for call in calls))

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
