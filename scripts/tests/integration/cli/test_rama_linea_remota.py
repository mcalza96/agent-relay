import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import repo_base  # noqa: E402
from worktree import close as cierre; from worktree import lines as lineas
from integracion import integracion
from worktree_fixture import lento


@integracion
@lento("repo git y origin bare temporales")
class RamaLineaRemota(unittest.TestCase):
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)
    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="rama-linea-remota-plantilla-")
        base = Path(cls.tmp_plantilla.name)
        repo = base / "repo"
        bare = base / "origin.git"
        repo.mkdir()
        subprocess.run(["git", "init", "-q", "-b", "main", str(repo)],
                       check=True, capture_output=True)
        subprocess.run(["git", "init", "-q", "--bare", str(bare)],
                       check=True, capture_output=True)
        repo_base.ejecutar(repo, "config", "user.name", "Test")
        repo_base.ejecutar(repo, "config", "user.email", "test@example.invalid")
        (repo / "f").write_text("base\n")
        repo_base.ejecutar(repo, "add", "f")
        repo_base.ejecutar(repo, "commit", "-qm", "base")
        repo_base.configurar_remote(repo, str(bare))
        repo_base.ejecutar(repo, "push", "-q", "origin", "main")
        repo_base.ejecutar(repo, "fetch", "-q", "origin")
        cls.tpl_repo = repo
        cls.tpl_bare = bare

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.repo = self.base / "repo"
        self.bare = self.base / "origin.git"
        repo_base.clonar(self.repo, origen=self.tpl_repo)
        repo_base.clonar(self.bare, origen=self.tpl_bare)
        repo_base.configurar_remote(self.repo, str(self.bare))
        self.root = self.base / "inbox"
        (self.root / ".lineas").mkdir(parents=True)
        (self.root / ".lanzar").mkdir()

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], check=True,
                              text=True, capture_output=True).stdout.strip()

    def line(self, name, branch=None):
        data = {"linea": name, "project": str(self.repo),
                "branch": branch or f"pm/{name}", "directory": str(self.base / f"linea-{name}")}
        (self.root / ".lineas" / f"{name}.json").write_text(json.dumps(data))
        return data

    def remote_branch(self, name, outside=False):
        self.git("branch", f"pm/{name}", "main")
        if outside:
            self.git("checkout", f"pm/{name}")
            (self.repo / "f").write_text("outside\n")
            self.git("commit", "-qam", "outside")
            self.git("checkout", "main")
        self.git("push", "-q", "origin", f"pm/{name}")
        self.git("fetch", "-q", "origin")

    def exists_remote(self, name):
        return subprocess.run(["git", "--git-dir", str(self.bare), "show-ref", "--verify",
                               f"refs/heads/pm/{name}"], capture_output=True).returncode == 0

    def test_prune_declosed_only_and_idempotent(self):
        self.remote_branch("closed")
        self.remote_branch("open", outside=True)
        self.remote_branch("discarded", outside=True)
        self.line("closed")
        self.line("open")
        self.line("discarded")
        result = lineas.prune_closed_remote_branches(str(self.root))
        self.assertEqual(result, {"borradas": ["closed"],
                                  "conservadas": ["discarded", "open"]})
        self.assertFalse(self.exists_remote("closed"))
        self.assertTrue(self.exists_remote("open"))
        self.assertTrue(self.exists_remote("discarded"))
        self.assertEqual(lineas.prune_closed_remote_branches(str(self.root)),
                         {"borradas": ["closed"], "conservadas": ["discarded", "open"]})

    def test_prune_con_linea_no_toca_otras_lineas_closed(self):
        # M-4310: `linea podar-remotas --linea mantenimiento` borró 11 ramas de otras líneas.
        self.remote_branch("propia")
        self.remote_branch("ajena")
        self.line("propia")
        self.line("ajena")
        result = lineas.prune_closed_remote_branches(str(self.root), "propia")
        self.assertEqual(result, {"borradas": ["propia"], "conservadas": []})
        self.assertTrue(self.exists_remote("ajena"))

    def test_cli_pasa_la_linea(self):
        import cli.dev_worktree as dev_worktree
        from unittest import mock
        with mock.patch.object(lineas, "prune_closed_remote_branches", return_value={}) as podar:
            dev_worktree.main(["linea", "podar-remotas", str(self.root), "--linea", "propia"])
        podar.assert_called_once_with(str(self.root), "propia")

    def test_prune_preserves_remote_tip_outside_main_and_annotates_line(self):
        self.remote_branch("outside", outside=True)
        self.line("outside")
        result = lineas.prune_closed_remote_branches(str(self.root))
        self.assertEqual(result["conservadas"], ["outside"])
        self.assertTrue(self.exists_remote("outside"))
        saved = json.loads((self.root / ".lineas" / "outside.json").read_text())
        self.assertIn("rama-remota", saved)

    def test_close_line_without_local_branch_deletes_integrated_remote(self):
        self.remote_branch("gone")
        self.git_fixture("branch", "-D", "pm/gone")
        self.line("gone")
        result = lineas.close_line(str(self.root), "gone", self.git_fixture("rev-parse", "main"), "unused-db")
        self.assertIn("closed", result)
        self.assertFalse(self.exists_remote("gone"))


if __name__ == "__main__":
    unittest.main()
