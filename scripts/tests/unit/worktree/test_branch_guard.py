"""WORKTREE-RAMA-AJENA: una guarda para el borrado de ramas y cierre tolerante.

Los dobles cubren la decisión de la guarda y el cierre con `--force`; los repos
git temporales comprueban la salida porcelana real, con huérfanos y con una
rama compartida por `--force`.
"""
from __future__ import annotations

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from worktree import branch_guard
import worktree.close as despliegue
import messaging.mailbox as inbox

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


REF = "refs/heads/dev/T-1"
TIP = "a" * 40
MAIN = "b" * 40


@lento('git real: crea un repo y worktrees temporales para verificar la guarda')
@integracion
class GuardaConGitReal(unittest.TestCase):
    def worktree_fixture(self):
        """Repo temporal con un commit; todo git pasa por `ejecutar_git` (T1)."""
        temporal = tempfile.TemporaryDirectory(prefix="rama-ajena-")
        self.addCleanup(temporal.cleanup)
        raiz = Path(temporal.name)
        self.project = str(raiz / "repo")
        Path(self.project).mkdir()

        def ejecutar_git(*argv):
            done = subprocess.run(["git", "-C", self.project, *argv], capture_output=True, text=True)
            if done.returncode:
                raise AssertionError(f"git {' '.join(argv)}: {done.stderr.strip()}")
            return done.stdout.strip()

        ejecutar_git("init", "-q")
        ejecutar_git("config", "user.email", "prueba@example.com")
        ejecutar_git("config", "user.name", "Prueba")
        (Path(self.project) / "f.txt").write_text("contenido\n")
        ejecutar_git("add", "f.txt")
        ejecutar_git("commit", "-qm", "inicial")
        return raiz, ejecutar_git

    def setUp(self):
        raiz, self.ejecutar_git = self.worktree_fixture()
        self.a = str(raiz / "A")
        self.b = str(raiz / "B")

    def _existe(self, ref=REF):
        return subprocess.run(["git", "-C", self.project, "show-ref", "--verify", "--quiet", ref]).returncode == 0

    def _porcelana(self):
        return subprocess.run(["git", "-C", self.project, "worktree", "list", "--porcelain"],
                              capture_output=True, text=True).stdout

    def test_rama_compartida_solo_se_borra_al_retirar_la_ultima(self):
        self.ejecutar_git("branch", "dev/T-1")
        self.ejecutar_git("worktree", "add", "-q", self.a, "dev/T-1")
        self.ejecutar_git("worktree", "add", "-q", "--force", self.b, "dev/T-1")
        motivo = branch_guard.delete_branch_if_free(
            self.project, REF, self.ejecutar_git("rev-parse", REF), excluir=self.a)
        self.assertIn(self.b, motivo)
        self.assertTrue(self._existe())
        self.ejecutar_git("worktree", "remove", "--force", self.a)
        self.assertIsNone(branch_guard.delete_branch_if_free(
            self.project, REF, self.ejecutar_git("rev-parse", REF), excluir=self.b))
        self.assertFalse(self._existe())

    def test_worktree_huerfano_se_detecta_por_su_branch_line(self):
        self.ejecutar_git("branch", "dev/T-1")
        self.ejecutar_git("worktree", "add", "-q", self.a, "dev/T-1")
        self.assertIn(f"branch {REF}", self._porcelana())
        self.ejecutar_git("update-ref", "-d", REF)
        # HEAD 0000..., pero la línea `branch` sigue en la porcelana.
        self.assertIn(f"branch {REF}", self._porcelana())


if __name__ == "__main__":
    unittest.main()
