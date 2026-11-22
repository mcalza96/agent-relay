"""Candados de aceptación para descartar y reabrir líneas."""
import json
import subprocess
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
        remote = self.base / "remote.git"
        subprocess.run(["git", "init", "--bare", str(remote)], check=True, capture_output=True)
        self.git("config", "remote.origin.pushurl", str(remote))
        subprocess.run(["git", "-C", str(self.project), "push", str(remote), "main:refs/heads/main"],
                       check=True, capture_output=True)
        for ref, sha in refs.items():
            subprocess.run(["git", "-C", str(self.project), "push", str(remote),
                            f"{sha}:refs/heads/{ref}"], check=True, capture_output=True)
        def gh(repo, *args):
            calls.append(args)
            if args == ("pr", "close", "7"):
                head = self.git("rev-parse", "pm/repost")
                archived = f"archive/pm/repost-{head[:8]}"
                remote_refs = subprocess.run(["git", "ls-remote", str(remote), "refs/heads/archive/*"],
                                              check=True, capture_output=True, text=True).stdout.splitlines()
                actual = {row.split()[1]: row.split()[0] for row in remote_refs}
                self.assertEqual(actual[f"refs/heads/{archived}"], head)
                self.assertEqual(subprocess.run(["git", "ls-remote", str(remote), "refs/heads/pm/repost"],
                                                check=True, capture_output=True, text=True).stdout, "")
                for sha in actual.values():
                    subprocess.run(["git", "--git-dir", str(remote), "cat-file", "-e", sha], check=True)
            if args == ("api", "repos/owner/app/pulls/7"):
                return json.dumps({"state": state, "merged": False})
            return "{}"
        return patch.object(pr_watch, "_gh", side_effect=gh)

    def test_archiva_tips_divergentes_y_ambos_objetos_sin_perdida(self):
        line = self.abrir()
        # El remoto obtiene un commit hermano desde main; el tip local no se publica.
        main_sha = self.git("rev-parse", "main")
        self.git("checkout", "-qb", "caso-remoto", "main")
        self.git("commit", "--allow-empty", "-qm", "historia remota", repo=self.project)
        remote_sha = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        self.git("commit", "--allow-empty", "-qm", "commit local", repo=line["directory"])
        local_sha = self.git("rev-parse", "HEAD", repo=line["directory"])
        self.assertNotEqual(local_sha, remote_sha)
        self.assertNotEqual(self.git("merge-base", local_sha, remote_sha), local_sha)
        self.assertNotEqual(self.git("merge-base", local_sha, remote_sha), remote_sha)
        calls = []
        with self.gh_descartar(calls, refs={"pm/repost": remote_sha}):
            bare = self.base / "remote.git"
            self.assertNotEqual(subprocess.run(["git", "--git-dir", str(bare), "cat-file", "-e", local_sha]).returncode, 0)
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "preservar"])
        self.assertEqual(self.git("rev-parse", "refs/heads/archive/pm/repost-" + local_sha[:8]), local_sha)
        self.assertNotEqual(remote_sha, local_sha)
        self.assertFalse(Path(line["directory"]).exists())
        refs = subprocess.run(["git", "ls-remote", str(self.base / "remote.git"), "refs/heads/archive/pm/repost-*"],
                              check=True, capture_output=True, text=True).stdout
        self.assertIn(local_sha, refs)
        self.assertIn(remote_sha, refs)
        self.assertIn(main_sha, self.git("rev-list", "--all", repo=str(self.base / "remote.git")))
        for sha in (local_sha, remote_sha):
            subprocess.run(["git", "--git-dir", str(self.base / "remote.git"), "cat-file", "-e", sha], check=True)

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
        original_git = dw_lineas.git
        with self.gh_descartar(calls, state="closed", refs={"pm/repost": sha}):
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
        self.assertFalse(any(call == ("pr", "close", "7") for call in calls))

    def test_archivo_remoto_con_sha_distinto_aborta_y_conserva_linea(self):
        line = self.abrir()
        self.git("commit", "--allow-empty", "-qm", "commit para archivo", repo=line["directory"])
        sha = self.git("rev-parse", "HEAD", repo=line["directory"])
        other = self.git("rev-parse", "main")
        calls = []
        archive = "archive/pm/repost-" + sha[:8]
        with self.gh_descartar(calls, refs={"pm/repost": sha, archive: other}):
            with self.assertRaisesRegex(ValueError, "tiene otro SHA"):
                dw_lineas.discard_line(str(self.root), "repost", "colisión")
        self.assertTrue(Path(line["directory"]).exists())
        self.assertEqual(self.git("rev-parse", "pm/repost"), sha)
        self.assertEqual(json.loads((self.root / ".lineas/repost.json").read_text())["status"], "open")
        self.assertFalse(("pr", "close", "7") in calls)

    def test_falla_transporte_no_cierra_pr_ni_retira_linea_local(self):
        line = self.abrir()
        local_sha = self.git("rev-parse", "pm/repost")
        calls = []
        with self.gh_descartar(calls):
            original_run = subprocess.run
            def fail_push(args, *a, **kw):
                if isinstance(args, list) and "push" in args and "--atomic" in args:
                    return subprocess.CompletedProcess(args, 1, "", "transporte interrumpido")
                return original_run(args, *a, **kw)
            with patch.object(dw_lineas.subprocess, "run", side_effect=fail_push):
                with self.assertRaisesRegex(ValueError, "transporte interrumpido"):
                    dw_lineas.discard_line(str(self.root), "repost", "transporte")
        self.assertTrue(Path(line["directory"]).exists())
        self.assertEqual(self.git("rev-parse", "pm/repost"), local_sha)
        self.assertEqual(json.loads((self.root / ".lineas/repost.json").read_text())["status"], "open")
        self.assertFalse(("pr", "close", "7") in calls)

    def test_lease_rechaza_avance_concurrente_y_conserva_estado(self):
        line = self.abrir()
        observed_sha = self.git("rev-parse", "pm/repost")
        self.git("checkout", "-qb", "carrera-remota", observed_sha)
        self.git("commit", "--allow-empty", "-qm", "avance concurrente", repo=self.project)
        concurrent_sha = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        calls = []
        remote = self.base / "remote.git"
        with self.gh_descartar(calls, refs={"pm/repost": observed_sha}):
            original_run = subprocess.run
            injected = False

            def advance_before_atomic_push(args, *a, **kw):
                nonlocal injected
                if isinstance(args, list) and "push" in args and "--atomic" in args and not injected:
                    injected = True
                    subprocess.run(["git", "-C", str(self.project), "push", str(remote),
                                    f"{concurrent_sha}:refs/heads/pm/repost"], check=True,
                                   capture_output=True)
                return original_run(args, *a, **kw)

            with patch.object(dw_lineas.subprocess, "run", side_effect=advance_before_atomic_push):
                with self.assertRaisesRegex(ValueError, "no se pudo archivar el historial remoto"):
                    dw_lineas.discard_line(str(self.root), "repost", "carrera")

        self.assertTrue(injected)
        self.assertTrue(Path(line["directory"]).exists())
        self.assertEqual(self.git("rev-parse", "pm/repost"), observed_sha)
        self.assertEqual(json.loads((self.root / ".lineas/repost.json").read_text())["status"], "open")
        self.assertNotIn(("pr", "close", "7"), calls)
        reachable = subprocess.run(["git", "--git-dir", str(remote), "rev-list", "--all"],
                                   check=True, capture_output=True, text=True).stdout.splitlines()
        self.assertIn(concurrent_sha, reachable)
        current = subprocess.run(["git", "ls-remote", str(remote), "refs/heads/pm/repost"],
                                 check=True, capture_output=True, text=True).stdout.split()
        self.assertEqual(current, [concurrent_sha, "refs/heads/pm/repost"])

    def test_descartar_reabrir_publicar_mismo_nombre_desde_main_sin_archivo(self):
        line = self.abrir()
        self.git("commit", "--allow-empty", "-qm", "historia archivada sintética", repo=line["directory"])
        calls = []
        with self.gh_descartar(calls):
            result = dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "línea inválida"])
        self.assertEqual(result, 0)
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual((saved["status"], saved["motivo"]), ("discarded", "línea inválida"))
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git("branch", "--list", "pm/repost"), "")
        archived_sha = saved["archivo_sha"]
        reopened = self.abrir()
        self.assertEqual(reopened["status"], "open")
        reopened_sha = self.git("rev-parse", "pm/repost")
        main_sha = self.git("rev-parse", "main")
        self.assertEqual(reopened_sha, main_sha)
        self.assertNotEqual(subprocess.run(["git", "-C", str(self.project), "merge-base", "--is-ancestor",
                                            archived_sha, reopened_sha]).returncode, 0)
        self.git("push", str(self.base / "remote.git"), "pm/repost:refs/heads/pm/repost")
        published = subprocess.run(["git", "ls-remote", str(self.base / "remote.git"),
                                    "refs/heads/pm/repost"], check=True, capture_output=True, text=True).stdout.split()
        self.assertEqual(published, [main_sha, "refs/heads/pm/repost"])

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
