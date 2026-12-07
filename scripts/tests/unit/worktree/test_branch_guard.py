"""WORKTREE-RAMA-AJENA: una guarda para el borrado de ramas y cierre tolerante.

Los dobles cubren la decisión de la guarda y el cierre con `--force`; los repos
git temporales comprueban la salida porcelana real, con huérfanos y con una
rama compartida por `--force`.
"""
from __future__ import annotations

from contextlib import ExitStack
import contextlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import branch_guard
from worktree import close as dw_cierre; from worktree import lines as dw_lineas; from worktree import state as dw_nucleo
import worktree.close as despliegue
import gate.queue as gate_cola
import messaging.mailbox as inbox

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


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


@lento('git real: repo temporal con la rama compartida por dos pedidos')
@integracion
class DescartarRamaCompartida(unittest.TestCase):
    """DESCARTAR-RAMA-CON-PR: descartar A conserva la rama de B con PR abierta.

    Repo git temporal y recibos reales de la gestión; el retiro de worktrees y
    los efectos de sesión/cola se doblan para aislar la decisión de la guarda.
    """

    RAMA = "dev/compartida"
    PR = 7

    def _git(self, *args):
        hecho = subprocess.run(["git", "-C", self.project, *args], capture_output=True, text=True)
        if hecho.returncode:
            raise AssertionError(f"git {' '.join(args)}: {hecho.stderr.strip()}")
        return hecho.stdout.strip()

    def _existe(self):
        return subprocess.run(["git", "-C", self.project, "show-ref", "--verify", "--quiet",
                               f"refs/heads/{self.RAMA}"]).returncode == 0

    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="descartar-rama-")
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.project = str(base / "repo")
        Path(self.project).mkdir()
        config_local(Path(self.project)).write_text(
            f'gestion = "{base / "gestion"}"\n')
        self._git("init", "-q", "-b", "main")
        self._git("config", "user.email", "prueba@example.com")
        self._git("config", "user.name", "Prueba")
        (Path(self.project) / "f.txt").write_text("contenido\n")
        self._git("add", "f.txt")
        self._git("commit", "-qm", "inicial")
        self.tip = self._git("rev-parse", "HEAD")
        self._git("branch", self.RAMA)
        self.ids = {}
        for letra in ("A", "B"):
            pid = f"T-1--PM-x--{letra}"
            directorio = str(base / ".scrum-worktrees" / Path(self.project).name / pid)
            entry = {"id": pid, "project": self.project, "ticket": "T-1", "pm": "PM-x",
                     "session": f"ses-{letra}", "branch": self.RAMA, "rama_pr": self.RAMA,
                     "base": self.tip, "gestion": str(base / "gestion"),
                     "directory": directorio}
            with (Path(self.root) / ".lanzar" / "log").open("a") as f:
                f.write(json.dumps(entry) + "\n")
            datos = dict(entry, status="delivered", commit=self.tip, pr=self.PR,
                         pr_branch=self.RAMA, pr_head=self.tip)
            dw_nucleo.receipt(self.root, pid).write_text(json.dumps(datos))
            self.ids[letra] = pid

    def _descartar(self, letra):
        pila = ExitStack()
        self.addCleanup(pila.close)
        pila.enter_context(patch.object(gate_cola, "retirar_pedido"))
        pila.enter_context(patch.object(dw_cierre, "_idle"))
        pila.enter_context(patch.object(dw_cierre, "_en_main", return_value=False))
        pila.enter_context(patch.object(dw_cierre, "revertir_integra"))
        pila.enter_context(patch.object(dw_cierre, "_commit",
                                       side_effect=lambda _repo, valor: valor))
        pila.enter_context(patch.object(dw_cierre, "_retirar_worktree"))
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            resultado = dw_cierre.descartar(self.root, self.ids[letra], "ya no va", "db-falsa")
        return resultado, stderr.getvalue()

    def test_descartar_A_conserva_la_rama_y_descartar_B_la_borra(self):
        primero, aviso = self._descartar("A")
        self.assertEqual(primero["status"], "descartado")
        self.assertTrue(self._existe(),
                        "descartar A borró la rama que sigue viva en B con PR abierta")
        self.assertIn("no se borra", aviso)
        self.assertIn(self.RAMA, aviso)

        segundo, _aviso = self._descartar("B")
        self.assertEqual(segundo["status"], "descartado")
        self.assertFalse(self._existe())


if __name__ == "__main__":
    unittest.main()
