"""Candados del barrido: retira worktrees de pedidos terminales, nunca entregas vivas."""
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest

from integracion import integracion
import worktree_fixture
from worktree_fixture import lento

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import stale_worktrees as sw  # noqa: E402


@integracion
@lento("reap real sobre worktrees del fixture de git, con conserva de cambios")
class WorktreesTerminalesTest(unittest.TestCase):
    """Un worktree de dev con recibo terminal sale en la misma pasada del reap."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = os.path.join(self.tmp.name, "repo")
        worktree_fixture.init_desde_plantilla(self.repo)
        self.addCleanup(worktree_fixture.cleanup, self.repo)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.lanzar = os.path.join(self.gestion, "inbox", ".lanzar")
        os.makedirs(self.lanzar, exist_ok=True)

    def git(self, *args, cwd=None):
        return subprocess.run(["git", "-C", cwd or self.repo, *args],
                              check=True, capture_output=True, text=True).stdout

    def gitdir(self, path):
        return self.git("rev-parse", "--absolute-git-dir", cwd=path).strip()

    def branches(self):
        return self.git("branch", "--list", "--format=%(refname:short)").split()

    def archivos_de(self, rama):
        return self.git("ls-tree", "-r", "--name-only", rama)

    def add_dev(self, pid, status):
        """Worktree de dev con metadata y recibo legible en el estado dado."""
        nombre = "wt-" + pid.lower()
        path = os.path.join(self.tmp.name, nombre)
        branch = "dev/" + pid
        self.git("worktree", "add", "-q", "-b", branch, path, "main")
        gd = self.gitdir(path)
        meta = {"id": pid, "project": self.repo, "branch": branch, "base": "main",
                "gestion": self.gestion, "directory": os.path.realpath(path), "session": "s-1"}
        with open(os.path.join(gd, "scrum-dev.json"), "w") as f:
            json.dump(meta, f)
        recibo = os.path.join(self.lanzar, pid + ".delivery")
        with open(recibo, "w") as f:
            json.dump({"id": pid, "status": status, "ticket": "WORKTREES-TERMINALES"}, f)
        self.age(path, 48)
        return path, recibo

    def age(self, path, hours):
        gd = self.gitdir(path)
        old = time.time() - hours * 3600
        for f in ("HEAD", "index", os.path.join("logs", "HEAD")):
            if os.path.exists(os.path.join(gd, f)):
                os.utime(os.path.join(gd, f), (old, old))

    def reap(self):
        return "\n".join(sw.reap(self.repo, "main", set(), older=24))

    def test_1_superseded_se_retira_y_la_rama_queda(self):
        path, _ = self.add_dev("SUP-1", "superseded")
        out = self.reap()
        self.assertIn("removed", out, out)
        self.assertFalse(os.path.exists(path), out)
        self.assertIn("dev/SUP-1", self.branches(), out)

    def test_2_archivado_se_retira(self):
        path, recibo = self.add_dev("SUP-2", "superseded")
        archivo = os.path.join(self.lanzar, "archivo", "2026-11")
        os.makedirs(archivo, exist_ok=True)
        os.rename(recibo, os.path.join(archivo, os.path.basename(recibo)))
        out = self.reap()
        self.assertIn("removed", out, out)
        self.assertFalse(os.path.exists(path), out)
        self.assertIn("dev/SUP-2", self.branches(), out)

    def test_3_delivered_se_conserva_y_el_mensaje_dice_delivered(self):
        path, recibo = self.add_dev("ENT-3", "delivered")
        with open(recibo) as f:
            self.assertNotIn("linea_integrada", json.load(f))
        out = self.reap()
        self.assertTrue(os.path.exists(path), out)
        self.assertIn("kept", out, out)
        self.assertIn("delivered", out, out)
        self.assertNotIn("pendiente de cierre verificado", out, out)

    def test_4_terminal_con_cambio_sin_commit_se_guarda_en_conserva(self):
        path, _ = self.add_dev("SUP-4", "superseded")
        cambio = os.path.join(path, "cambio.txt")
        with open(cambio, "w") as f:
            f.write("trabajo sin commitear")
        out = self.reap()
        self.assertFalse(os.path.exists(path), out)
        self.assertIn("conserva/wt-wt-sup-4", self.branches(), out)
        self.assertIn("cambio.txt", self.archivos_de("conserva/wt-wt-sup-4"))


if __name__ == "__main__":
    unittest.main()
