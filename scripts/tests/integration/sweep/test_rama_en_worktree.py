"""Candado RAMA-EN-WORKTREE: una línea viva checked out en otro worktree no
debe salir como rama huérfana en el aviso de restos del barrido.

`git branch --list` marca con `+ ` la rama checked out en un worktree; el
barrido debe pedir `%(refname:short)` para no parsear marcadores de la salida
humana. Usa repo y worktree reales: clase de integración.
"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import sweep.sweep as barrido
from integracion import integracion
from worktree_fixture import lento  # noqa: E402


@integracion
class RamaEnWorktreeTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name).resolve()
        self.repo = self.base / "repo"
        self.root = self.base / "inbox"
        (self.root / ".lineas").mkdir(parents=True)
        self.repo.mkdir()
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "Test")
        self.git("config", "user.name", "Test")
        (self.repo / "f").write_text("base\n")
        self.git("add", "f")
        self.git("commit", "-qm", "base")

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], check=True,
                              text=True, capture_output=True).stdout.strip()

    def line(self, name, status="open"):
        data = {"linea": name, "status": status, "project": str(self.repo),
                "branch": f"pm/{name}", "directory": str(self.base / f"linea-{name}")}
        (self.root / ".lineas" / f"{name}.json").write_text(json.dumps(data))
        return data

    def worktree(self, name):
        directory = str(self.base / f"linea-{name}")
        self.git("worktree", "add", "-q", "-b", f"pm/{name}", directory, "main")
        return directory

    # Rojo sin el fix: `pm/x` registrada y checked out en un worktree adicional
    # hoy sale como «rama huerfana + pm/x»; con el fix no genera ningún resto.
    @lento('git real: worktree adicional con la línea viva checked out')
    def test_linea_viva_en_worktree_no_genera_resto(self):
        self.line("x")
        self.worktree("x")
        restos = barrido.restos_de_lineas(str(self.root), str(self.repo))
        self.assertEqual([r for r in restos if "pm/x" in r], [])

    # Una `pm/y` sin registro sigue saliendo como huérfana, pero con el nombre
    # limpio en el comando (sin el marcador `+ ` de la salida humana).
    @lento('git real: rama huérfana checked out en un worktree')
    def test_rama_sin_registro_sale_huerfana_con_nombre_limpio(self):
        self.worktree("y")
        restos = barrido.restos_de_lineas(str(self.root), str(self.repo))
        mias = [r for r in restos if "pm/y" in r]
        self.assertEqual(len(mias), 1)
        self.assertIn("sin registro", mias[0])
        self.assertIn("branch -D pm/y", mias[0])
        self.assertNotIn("+ pm/y", mias[0])


if __name__ == "__main__":
    unittest.main()
