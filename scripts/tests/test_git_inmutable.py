"""Candados de GIT-INMUTABLE: memoria sobre args inmutables y fixture sin git.

El censo de procesos lo da el guard de `tests/__init__.py`; aquí se mide con un
espía sobre `subprocess.run`, que es el único punto por el que `dw.nucleo.git`
y el fixture lanzan git.
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

from dw import entrega as dw_entrega
from dw import nucleo as dw_nucleo
from dw import registro as dw_registro
import worktree_fixture
from integracion import integracion
from test_dev_worktree import DevWorktreeFixture

SHA = "a" * 40
SHA2 = "b" * 40

# Medido tras el cambio sobre el fixture de test_dev_worktree: el re-registro
# (segunda llamada, misma entrega) lanza 8 git; la base sin el fix lanza 11.
N_GIT_REGISTRAR_PR = 8


class FijaSoloInmutableTest(unittest.TestCase):
    """Candado 1: ramas, HEAD y SHA abreviados nunca se memorizan."""

    def test_rechaza_mutables(self):
        mutables = (
            ("rev-parse", "HEAD"),
            ("rev-parse", "main"),
            ("rev-parse", "refs/heads/main"),
            ("rev-parse", "abc1234"),
            ("rev-parse", "a" * 39),
            ("show", "HEAD:a.txt"),
            ("show", "abc1234:a.txt"),
            ("diff", "--name-only", "HEAD", SHA2),
            ("diff", "--name-only", "abc1234", SHA2),
            ("merge-base", "--is-ancestor", "main", SHA2),
            ("ls-tree", "-r", "HEAD"),
        )
        for args in mutables:
            self.assertFalse(dw_nucleo._fija(args), args)

    def test_acepta_inmutables(self):
        fijas = (
            ("rev-parse", SHA),
            ("show", SHA + ":a.txt"),
            ("diff", "--name-only", SHA, SHA2),
            ("diff", "--name-only", "--no-renames", SHA, SHA2),
            ("merge-base", SHA, SHA2),
            ("merge-base", "--is-ancestor", SHA, SHA2),
            ("ls-tree", "-r", SHA),
            ("check-ref-format", "--branch", "mi/rama"),
        )
        for args in fijas:
            self.assertTrue(dw_nucleo._fija(args), args)


@integracion
@worktree_fixture.lento("crea un repo y un worktree reales para medir cleanup")
class CleanupSinProcesosTest(unittest.TestCase):
    """Candado 3: cleanup del fixture bajo el temporal lanza cero procesos."""

    def test_cleanup_lanza_cero_procesos(self):
        with tempfile.TemporaryDirectory(prefix="gi-cleanup-") as tmp:
            project = Path(tmp) / "app"
            worktree_fixture.init_desde_plantilla(project)
            worktree = project.parent / ".scrum-worktrees" / project.name / "pedido"
            worktree.parent.mkdir(parents=True, exist_ok=True)
            worktree_fixture.crear_worktree(project, worktree, "dev/pedido", "main")
            self.assertTrue(worktree.exists())
            lanzados = []
            real = subprocess.run

            def espia(*args, **kwargs):
                lanzados.append(args[0] if args else kwargs.get("args"))
                return real(*args, **kwargs)

            with patch.object(subprocess, "run", side_effect=espia):
                worktree_fixture.cleanup(str(project))
            self.assertEqual(lanzados, [])
            self.assertFalse(worktree.exists())


@integracion
@worktree_fixture.lento("cuenta los git reales de dos registros sobre el fixture")
class RegistrarPrGitAcotadoTest(DevWorktreeFixture, unittest.TestCase):
    """Candado 2: re-registrar sobre el fixture no excede N procesos git."""
    prefijo = DevWorktreeFixture.prefijo
    prefijo_entregado = DevWorktreeFixture.prefijo_entregado

    def test_registrar_pr_no_excede_n_git(self):
        entry, sha = self.prefijo_entregado()
        self.pr_number, self.pr_sha, self.pr_branch = 1, sha, entry["branch"]
        self.approve_head(1, sha)
        lanzados = []
        real = subprocess.run

        def espia(*args, **kwargs):
            cmd = args[0] if args else kwargs.get("args")
            if isinstance(cmd, (list, tuple)) and cmd and cmd[0] == "git":
                lanzados.append(list(cmd))
            return real(*args, **kwargs)

        with patch.object(subprocess, "run", side_effect=espia):
            dw_registro.register_pr(str(self.root), entry["id"], 1, sha)
            anteriores = len(lanzados)
            dw_registro.register_pr(str(self.root), entry["id"], 1, sha)
        duplicados = len(lanzados) - anteriores
        self.assertLessEqual(duplicados, N_GIT_REGISTRAR_PR,
                             f"git del re-registro: {duplicados}")
