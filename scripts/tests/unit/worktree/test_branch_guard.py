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
import worktree.preview as preview_process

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


@lento('cierra sobre git real y el binario relay: verificar_cierre y sello salen del puente')
@integracion
class CierreHuerfano(unittest.TestCase):
    """`close` con dobles: HEAD a ref inexistente, dentro y fuera de main."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.project = str(self.base / "proj")
        self.directory = str(self.base / "wt")
        self.branch = "dev/T-1--PM-x--001"
        self.ref = f"refs/heads/{self.branch}"
        self.recibo = self.base / "T-1.delivery"
        self.entry = {"id": "T-1--PM-x--001", "project": self.project, "ticket": "T-1",
                      "pm": "PM-x", "session": "ses-1", "branch": self.branch,
                      "base": "d" * 40, "gestion": str(self.base / "gestion"),
                      "directory": self.directory}
        Path(self.directory).mkdir()

    def _cerrar(self, en_main):
        data = {k: self.entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(commit=TIP, status="delivered", pr=7, pr_repo="owner/app",
                    pr_head=TIP, pr_branch=self.branch,
                    preview={"pid": 1, "port": 3101, "cwd": self.directory, "started": "x", "sha": TIP})
        self.recibo.write_text(json.dumps(data))
        llamadas, retirados = [], []

        def git_falso(repo, *args):
            llamadas.append(args)
            if args == ("worktree", "list", "--porcelain"):
                return f"worktree /repo\nHEAD {MAIN}\nbranch refs/heads/main\n"
            if args == ("rev-parse", "HEAD"):
                raise ValueError("HEAD apunta a una ref inexistente")
            if args == ("rev-parse", "refs/heads/main"):
                return MAIN
            if args == ("rev-parse", "refs/remotes/origin/main"):
                return MAIN
            if args == ("rev-parse", f"refs/remotes/origin/{self.branch}"):
                return TIP
            if args[:2] == ("update-ref", "-d"):
                return ""
            if args[:3] == ("push", "origin", "--delete"):
                return ""
            raise AssertionError(f"git inesperado: {args!r}")

        def run_falso(*args, **kwargs):
            cmd = list(args[0])
            if "--verify" in cmd and cmd[-1] == self.ref:
                return subprocess.CompletedProcess(cmd, 0, TIP + "\n", "")
            if "--verify" in cmd and cmd[-1] == f"refs/remotes/origin/{self.branch}":
                return subprocess.CompletedProcess(cmd, 0, "", "")
            if len(cmd) > 3 and cmd[3] == "fetch":
                return subprocess.CompletedProcess(cmd, 0, "", "")
            raise AssertionError(f"run inesperado: {cmd!r}")

        en_main_set = {(MAIN, MAIN)}
        if en_main:
            en_main_set.add((TIP, MAIN))
        pila = ExitStack()
        self.addCleanup(pila.close)
        pila.enter_context(patch.object(dw_cierre, "_entry", return_value=self.entry))
        pila.enter_context(patch.object(dw_cierre, "receipt", return_value=self.recibo))
        pila.enter_context(patch.object(dw_cierre, "_idle"))
        pila.enter_context(patch.object(dw_cierre, "_commit", side_effect=lambda repo, valor: valor))
        pila.enter_context(patch.object(dw_cierre, "git", side_effect=git_falso))
        pila.enter_context(patch.object(dw_nucleo, "git", side_effect=git_falso))
        pila.enter_context(patch.object(dw_lineas, "git", side_effect=git_falso))
        pila.enter_context(patch.object(dw_lineas, "_ancestor", return_value=True))
        pila.enter_context(patch("subprocess.run", side_effect=run_falso))
        pila.enter_context(patch.object(dw_cierre, "metadata", return_value={
            k: self.entry[k] for k in ("id", "project", "branch", "base", "gestion", "directory")}))
        pila.enter_context(patch.object(dw_cierre, "_integrated"))
        pila.enter_context(patch.object(dw_cierre, "_ancestor", side_effect=(
            lambda repo, viejo, nuevo: (viejo, nuevo) in en_main_set)))
        pila.enter_context(patch.object(inbox, "launch_lock"))
        pila.enter_context(patch.object(dw_cierre, "_preview_extra", return_value=None))
        pila.enter_context(patch.object(dw_cierre, "_retirar_worktree", side_effect=(
            lambda repo, directory, forzado=False: retirados.append((directory, forzado)))))
        pila.enter_context(patch.object(despliegue, "_estado_despliegue", return_value={"estado": "sin"}))
        pila.enter_context(patch.object(despliegue, "_aviso_despliegue", return_value=""))
        pila.enter_context(patch.object(preview_process, "detener"))
        return dw_cierre.close("inbox-falso", self.entry["id"], MAIN, "db-falsa"), retirados

    def test_huerfano_en_main_cierra_y_retira_con_force(self):
        resultado, retirados = self._cerrar(en_main=True)
        self.assertEqual(resultado["status"], "closed")
        self.assertEqual(resultado["cerrado-por"], f"integracion-en-main {MAIN}")
        self.assertEqual(retirados, [(self.directory, True)])
        self.assertEqual(json.loads(self.recibo.read_text())["status"], "closed")

    def test_huerfano_fuera_de_main_sigue_el_error(self):
        with self.assertRaisesRegex(ValueError, "sin commit"):
            self._cerrar(en_main=False)
        self.assertEqual(json.loads(self.recibo.read_text())["status"], "delivered")


if __name__ == "__main__":
    unittest.main()
