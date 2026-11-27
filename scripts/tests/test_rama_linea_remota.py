import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw import cierre, lineas
from integracion import integracion
from worktree_fixture import lento


@integracion
@lento("repo git y origin bare temporales")
class RamaLineaRemota(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.repo = self.base / "repo"
        self.bare = self.base / "origin.git"
        self.root = self.base / "inbox"
        (self.root / ".lineas").mkdir(parents=True)
        (self.root / ".lanzar").mkdir()
        subprocess.run(["git", "init", "-q", "-b", "main", str(self.repo)], check=True, capture_output=True)
        subprocess.run(["git", "init", "-q", "--bare", str(self.bare)], check=True, capture_output=True)
        self.git("config", "user.name", "Test")
        self.git("config", "user.email", "test@example.invalid")
        (self.repo / "f").write_text("base\n")
        self.git("add", "f")
        self.git("commit", "-qm", "base")
        self.git("remote", "add", "origin", str(self.bare))
        self.git("push", "-q", "origin", "main")
        self.git("fetch", "-q", "origin")

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], check=True,
                              text=True, capture_output=True).stdout.strip()

    def line(self, name, status, branch=None):
        data = {"linea": name, "status": status, "project": str(self.repo),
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
        self.remote_branch("open")
        self.remote_branch("discarded")
        self.line("closed", "closed")
        self.line("open", "open")
        self.line("discarded", "discarded")
        result = lineas.prune_closed_remote_branches(str(self.root))
        self.assertEqual(result, {"borradas": ["closed"], "conservadas": []})
        self.assertFalse(self.exists_remote("closed"))
        self.assertTrue(self.exists_remote("open"))
        self.assertTrue(self.exists_remote("discarded"))
        self.assertEqual(lineas.prune_closed_remote_branches(str(self.root)),
                         {"borradas": ["closed"], "conservadas": []})

    def test_prune_con_linea_no_toca_otras_lineas_closed(self):
        # M-4310: `linea podar-remotas --linea mantenimiento` borró 11 ramas de otras líneas.
        self.remote_branch("propia")
        self.remote_branch("ajena")
        self.line("propia", "closed")
        self.line("ajena", "closed")
        result = lineas.prune_closed_remote_branches(str(self.root), "propia")
        self.assertEqual(result, {"borradas": ["propia"], "conservadas": []})
        self.assertTrue(self.exists_remote("ajena"))

    def test_cli_pasa_la_linea(self):
        import dev_worktree
        from unittest import mock
        with mock.patch.object(lineas, "prune_closed_remote_branches", return_value={}) as podar:
            dev_worktree.main(["linea", "podar-remotas", str(self.root), "--linea", "propia"])
        podar.assert_called_once_with(str(self.root), "propia")

    def test_prune_preserves_remote_tip_outside_main_and_annotates_line(self):
        self.remote_branch("outside", outside=True)
        self.line("outside", "closed")
        result = lineas.prune_closed_remote_branches(str(self.root))
        self.assertEqual(result["conservadas"], ["outside"])
        self.assertTrue(self.exists_remote("outside"))
        saved = json.loads((self.root / ".lineas" / "outside.json").read_text())
        self.assertIn("rama-remota", saved)

    def test_close_line_without_local_branch_deletes_integrated_remote(self):
        self.remote_branch("gone")
        self.git("branch", "-D", "pm/gone")
        self.line("gone", "open")
        result = lineas.close_line(str(self.root), "gone", self.git("rev-parse", "main"), "unused-db")
        self.assertEqual(result["status"], "closed")
        self.assertFalse(self.exists_remote("gone"))


if __name__ == "__main__":
    unittest.main()
