import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import repo_base  # noqa: E402
from worktree import close as cierre; from worktree import close as lineas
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

    def test_close_line_without_local_branch_deletes_integrated_remote(self):
        self.remote_branch("gone")
        self.git_fixture("branch", "-D", "pm/gone")
        self.line("gone")
        result = lineas._nativo("cerrar", str(self.root), "--linea", "gone", "--integrado", self.git_fixture("rev-parse", "main"))
        self.assertIn("closed", result)
        self.assertFalse(self.exists_remote("gone"))


if __name__ == "__main__":
    unittest.main()
