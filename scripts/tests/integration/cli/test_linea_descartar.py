"""Candados de aceptación para descartar y reabrir líneas.

Borrar, no archivar (LINEA-CIERRE-LIMPIO punto 5): el retiro guarda el tip en
`sha_final` (y el remoto en `sha_remoto` si difería); ningún ref `archive/*`
se crea, ni local ni remoto. El respaldo es el SHA registrado, no una rama.
"""
import json
import subprocess
import sys
from pathlib import Path
from unittest.mock import patch
import unittest

from integracion import integracion
from dw_fixture import DevWorktreeFixture, abrir_linea
from worktree import lines as dw_lineas; from worktree import state as dw_nucleo
import cli.dev_worktree as dev_worktree
import worktree.pr_watch as pr_watch
from worktree_fixture import lento  # noqa: E402


def _proceso(*args, **kwargs):
    """T1: el subproceso lo lanza el helper, no el cuerpo del test."""
    return subprocess.run(*args, **kwargs)


@integracion
@lento('git real: refs, push/fetch a remoto bare y worktrees temporales')
class LineaDescartarTest(unittest.TestCase):
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)
    setUp, tearDown = DevWorktreeFixture.setUp, DevWorktreeFixture.tearDown
    gh, git, launch, commit = DevWorktreeFixture.gh, DevWorktreeFixture.git, DevWorktreeFixture.launch, DevWorktreeFixture.commit
    prefijo, prefijo_linea = DevWorktreeFixture.prefijo, DevWorktreeFixture.prefijo_linea

    def abrir(self):
        return abrir_linea(str(self.root), "repost", "PM-test", str(self.project))

    def entrega_integrada(self):
        _, entry, _ = self.prefijo_linea('repost', 'entrega uno', 'T-1--PM-test--001', integrar=True)
        return entry

    def gh_descartar(self, calls, state="open", refs=None, falla_cierre=None):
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
            if args[:2] == ("pr", "close") and falla_cierre is not None:
                raise ValueError(falla_cierre)
            if args == ("api", "repos/owner/app/pulls/7"):
                return json.dumps({"state": state, "merged": False})
            return "{}"
        return patch.object(pr_watch, "_gh", side_effect=gh)

    def test_descarta_con_remoto_divergente_guarda_ambos_sha_sin_archivar(self):
        line = self.abrir()
        # El remoto obtiene un commit hermano desde main; el tip local no se publica.
        main_sha = self.git_fixture("rev-parse", "main")
        self.git_fixture("checkout", "-qb", "caso-remoto", "main")
        self.git_fixture("commit", "--allow-empty", "-qm", "historia remota", repo=self.project)
        remote_sha = self.git_fixture("rev-parse", "HEAD")
        self.git_fixture("checkout", "-q", "main")
        self.git_fixture("commit", "--allow-empty", "-qm", "commit local", repo=line["directory"])
        local_sha = self.git_fixture("rev-parse", "HEAD", repo=line["directory"])
        self.assertNotEqual(local_sha, remote_sha)
        self.assertNotEqual(self.git_fixture("merge-base", local_sha, remote_sha), local_sha)
        self.assertNotEqual(self.git_fixture("merge-base", local_sha, remote_sha), remote_sha)
        calls = []
        with self.gh_descartar(calls, refs={"pm/repost": remote_sha}):
            bare = self.base / "remote.git"
            # El push por PATH no crea tracking refs: se registra el remoto
            # divergente como lo vería un fetch (solo lectura, sin red).
            self.git_fixture("update-ref", "refs/remotes/origin/pm/repost", remote_sha)
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "preservar"])
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "preservar")
        self.assertEqual(saved["sha_final"], local_sha)
        self.assertEqual(saved["sha_remoto"], remote_sha)
        self.assertIn("no se borra", saved["rama-remota"])
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "pm/repost"), "")
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        refs = _proceso(["git", "ls-remote", str(self.base / "remote.git"), "refs/heads/archive/*"],
                              check=True, capture_output=True, text=True).stdout
        self.assertEqual(refs, "")
        publicado = _proceso(["git", "ls-remote", str(self.base / "remote.git"), "refs/heads/pm/repost"],
                                   check=True, capture_output=True, text=True).stdout.split()
        self.assertEqual(publicado, [remote_sha, "refs/heads/pm/repost"])
        self.assertIn(main_sha, self.git_fixture("rev-list", "--all", repo=str(self.base / "remote.git")))
        # Sin pérdida: cada tip existe en su repo (el local ya no se publica,
        # el remoto divergente se conserva) y ambos quedan en el registro.
        for sha in (local_sha, remote_sha):
            _proceso(["git", "-C", str(self.project), "cat-file", "-e", sha], check=True)
        _proceso(["git", "--git-dir", str(self.base / "remote.git"), "cat-file", "-e", remote_sha],
                       check=True)

    def test_sin_remoto_guarda_sha_final_sin_archivar(self):
        line = self.abrir()
        self.git_fixture("commit", "--allow-empty", "-qm", "solo local", repo=line["directory"])
        sha = self.git_fixture("rev-parse", "HEAD", repo=line["directory"])
        calls = []
        with self.gh_descartar(calls, refs={}):
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "local"])
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "local")
        self.assertEqual(saved["sha_final"], sha)
        self.assertNotIn("sha_remoto", saved)
        self.assertNotIn("archivada", saved)
        self.assertNotIn("archivo_sha", saved)
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "pm/repost"), "")
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        self.assertEqual(calls, [])

    def test_sin_remoto_linea_nueva_registra_tip_real_sin_archivar(self):
        line = self.abrir()
        tip = self.git_fixture("rev-parse", "pm/repost")
        calls = []
        with self.gh_descartar(calls, refs={}):
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "vacía"])
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "vacía")
        self.assertEqual(saved["sha_final"], tip)
        self.assertEqual(saved["sha_final"], self.git_fixture("rev-parse", "main"))
        self.assertNotIn("sha_remoto", saved)
        self.assertNotIn("archivada", saved)
        self.assertNotIn("archivo_sha", saved)
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        self.assertEqual(calls, [])

    def test_descartar_reabrir_publicar_mismo_nombre_desde_main_sin_archivo(self):
        line = self.abrir()
        self.git_fixture("commit", "--allow-empty", "-qm", "historia propia", repo=line["directory"])
        calls = []
        with self.gh_descartar(calls, refs={}):
            result = dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "línea inválida"])
        self.assertEqual(result, 0)
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "línea inválida")
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "pm/repost"), "")
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        self.assertNotIn("sha_remoto", saved)
        propio = saved["sha_final"]
        reopened = self.abrir()
        self.assertEqual(reopened["linea"], "repost")
        reopened_sha = self.git_fixture("rev-parse", "pm/repost")
        main_sha = self.git_fixture("rev-parse", "main")
        self.assertEqual(reopened_sha, main_sha)
        self.assertNotEqual(_proceso(["git", "-C", str(self.project), "merge-base", "--is-ancestor",
                                            propio, reopened_sha]).returncode, 0)
        self.git_fixture("push", str(self.base / "remote.git"), "pm/repost:refs/heads/pm/repost")
        published = _proceso(["git", "ls-remote", str(self.base / "remote.git"),
                                    "refs/heads/pm/repost"], check=True, capture_output=True, text=True).stdout.split()
        self.assertEqual(published, [main_sha, "refs/heads/pm/repost"])

    def test_rechazo_de_commit_directo_recomienda_descartar_sin_revertir(self):
        line = self.abrir()
        (Path(line["directory"]) / "directo.txt").write_text("commit directo\n")
        self.git_fixture("add", "directo.txt", repo=line["directory"])
        self.git_fixture("commit", "-qm", "commit manual", repo=line["directory"])
        with self.assertRaises(ValueError) as caught:
            from worktree import register as registro
            registro._exigir_linea_solo_codigo(str(self.root), "repost")
        self.assertIn("linea descartar", str(caught.exception))
        self.assertNotIn("revierte el commit directo", str(caught.exception))
