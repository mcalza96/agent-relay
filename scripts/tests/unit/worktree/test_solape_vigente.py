"""COLA-REUBICA-SIN-SOLAPE: dos PRs al día sobre el mismo archivo se registran.

Rojo sin el fix: `register_pr` del segundo rechazaba «solapa archivos con el PR»
y frenaba una PR verde. La fila de merge prueba la fusión con main y devuelve
sola el conflicto de texto o el rojo; el rechazo por conflicto aquí se mantiene.
Dobles de git y gh: sin subprocess ni git directo (T1/T3).
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock


import worktree.register as despliegue  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import board.status as status  # noqa: E402
from worktree import approvals as dw_aprobaciones  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from worktree import register as dw_registro  # noqa: E402

BASE, MAIN, HEAD = "a" * 40, "b" * 40, "c" * 40
PID_UNO, PID_DOS = "T-SOL--PM-test--001", "T-SOL--PM-test--002"
ARCHIVO = "scripts/comun.py"


class SolapeVigenteTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.gestion = base / "gestion"
        self.project = base / "app"
        self.project.mkdir()
        self.entry_dos = self._entry(PID_DOS)
        self._recibo(PID_UNO, self._entry(PID_UNO), pr=1, pr_head=HEAD)
        self._recibo(PID_DOS, self.entry_dos)

    def _entry(self, pid):
        return {"id": pid, "project": str(self.project), "branch": f"dev/{pid}",
                "base": BASE, "gestion": str(self.gestion),
                "directory": str(Path(self.tmp.name) / "wt"), "session": f"ses_{pid}"}

    def _recibo(self, pid, entry, **extra):
        datos = {k: entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(status="delivered", commit=HEAD, **extra)
        inbox.write_request(str(dw_nucleo.receipt(self.root, pid)), datos)

    def _git(self, project, *args):
        if args[:1] == ("config",):
            return "git@github.com:owner/app.git\n"  # PR-UNICA-POR-CABEZA: origin válido
        if args[:2] == ("fetch", "origin"):
            return ""
        if args == ("rev-parse", "refs/remotes/origin/main"):
            return MAIN
        if args[0] == "merge-base":
            return BASE
        if args[:2] == ("diff", "--name-only"):
            return f"{ARCHIVO}\n"  # el mismo archivo en las dos PRs
        raise AssertionError(f"git inesperado: {args}")

    def _registrar(self, *, al_dia=True, fusion=None):
        observado = {"pr": 2, "pr_repo": "owner/app", "pr_branch": "dev/T-SOL--PM-test--002",
                     "pr_head": HEAD}
        parches = [
            mock.patch.object(dw_registro, "_entry",
                              side_effect=lambda root, pid: self.entry_dos),
            mock.patch.object(dw_registro, "_pedidos_de_pr", return_value=[]),
            mock.patch.object(dw_registro, "_pr_registration", return_value=observado),
            mock.patch.object(dw_registro, "git", side_effect=self._git),
            mock.patch.object(dw_registro, "_traer_revision", return_value=None),
            mock.patch.object(dw_registro, "_cambia_matriz_harness", return_value=False),
            mock.patch.object(dw_registro, "_rechazo_congela", return_value=None),
            mock.patch.object(dw_registro, "_exigir_frontera", return_value=None),
            mock.patch.object(dw_registro, "_ancestor", return_value=al_dia),
            mock.patch.object(dw_registro, "_rojo_sin_fix", return_value=None),
            mock.patch.object(status, "frenar", return_value=("ok", "")),
            mock.patch.object(pr_watch, "pull_identity", return_value=dict(observado)),
            mock.patch.object(pr_watch, "_gh", side_effect=lambda repo, *a: "owner/app\n"
                              if a[:2] == ("repo", "view") else json.dumps([[]])),
            mock.patch.object(despliegue, "_cupo_despliegue", return_value=1),
            mock.patch.object(despliegue, "_aviso_despliegue", return_value=""),
            mock.patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()),
            mock.patch.object(dw_aprobaciones, "merge_si_cumple", return_value=None),
            mock.patch.object(dw_registro, "_avisar_pr_al_po", return_value=None),
        ]
        if fusion is not None:
            parches.append(mock.patch.object(dw_registro, "_previa_fusion", return_value=fusion))
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            return dw_registro.register_pr(self.root, PID_DOS, 2, HEAD)

    def test_dos_prs_al_dia_con_solape_se_registran(self):
        """Candado COLA-REUBICA-SIN-SOLAPE (criterio 1)."""
        try:
            registrado = self._registrar()
        except ValueError as exc:
            self.fail(f"registrar-pr rechazó por solape: {exc}")
        self.assertEqual((registrado["pr"], registrado["pr_head"]), (2, HEAD))
        en_disco = json.loads(dw_nucleo.receipt(self.root, PID_DOS).read_text())
        self.assertEqual((en_disco["pr"], en_disco["pr_head"]), (2, HEAD))

    def test_registro_ya_no_tiene_solapado(self):
        """Criterio 2: el rechazo por solape desaparece del módulo."""
        self.assertFalse(hasattr(dw_registro, "_solapado_con_otro_pr"))

    def test_conflicto_con_main_sigue_rechazando(self):
        """Criterio 3: solo el conflicto de texto vuelve al PM."""
        with self.assertRaisesRegex(ValueError, "atrasa origin/main con conflicto"):
            self._registrar(al_dia=False, fusion=(False, "", [ARCHIVO]))
        self.assertNotIn("pr", json.loads(
            dw_nucleo.receipt(self.root, PID_DOS).read_text()))


if __name__ == "__main__":
    unittest.main()
