"""Candados CIERRE-UNTRACKED: `_avanzar_main` ignora lo sin seguimiento.

Con MERGE-AUTO, justo después de un merge el checkout de main compartido queda
atrás y puede tener un directorio sin seguimiento del dueño (PR #233: `?? .codex/`).
`git status --porcelain` lo listaba y el cierre creía que main estaba "en uso",
frenando el cierre automático en cada merge.

Los tres candados usan repositorios git reales (temporales), sin dobles: el
checkout de main está atrasado un commit respecto de origin/main y se comprueba
el efecto real de `git merge --ff-only`.

- Rojo sin el fix: con `?? .codex/` el avance llega a origin/main y el directorio
  sigue ahí (el código viejo lanzaba ValueError "main está en uso...").
- Con un archivo CON seguimiento modificado, rechaza como hoy.
- Con un archivo SIN seguimiento que el avance crearía, falla con el error de git
  y no pierde nada (ni el archivo ni el avance).
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import repo_base  # noqa: E402
from worktree import state as nucleo  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


@integracion
@lento('repositorios git reales con bare propio y merge --ff-only sobre main atrasado')
class CierreUntrackedTest(unittest.TestCase):
    @staticmethod
    def _ejecutar(repo, *args, check=True):
        return subprocess.run(
            ["git", "-C", str(repo), *args], check=check, capture_output=True, text=True)

    @classmethod
    def setUpClass(cls):
        # Una vez por clase: main local en A y origin/main en B (un commit por
        # delante). Cada test clona ambos sin lanzar git.
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="cierre-untracked-plantilla-")
        base = Path(cls.tmp_plantilla.name).resolve()
        origin = base / "origin.git"
        project = base / "proj"
        subprocess.run(["git", "init", "-q", "--bare", str(origin)],
                       check=True, capture_output=True)
        project.mkdir()
        repo = repo_base.ejecutar
        subprocess.run(["git", "init", "-qb", "main", str(project)],
                       check=True, capture_output=True)
        repo(project, "config", "user.name", "Fixture")
        repo(project, "config", "user.email", "fixture@example.invalid")
        (project / "base.txt").write_text("base\n")
        repo(project, "add", ".")
        repo(project, "commit", "-qm", "A")
        repo(project, "remote", "add", "origin", str(origin))
        repo(project, "push", "-q", "origin", "main")
        cls.tpl_main_old = repo(project, "rev-parse", "refs/heads/main")
        # Un commit B en rama lateral adelanta origin/main; el main local se queda en A.
        avance = base / "avance"
        repo(project, "worktree", "add", "-qb", "avance", str(avance), "main")
        (avance / "nuevo.txt").write_text("del remoto\n")
        repo(avance, "add", ".")
        repo(avance, "commit", "-qm", "B")
        repo(avance, "push", "-q", "origin", "avance:main")
        repo(project, "fetch", "-q", "origin", "main")
        cls.tpl_remote = repo(project, "rev-parse", "refs/remotes/origin/main")
        assert cls.tpl_main_old != cls.tpl_remote
        cls.tpl_origin = origin
        cls.tpl_project = project

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name).resolve()
        self.project = self.base / "proj"
        self.origin = self.base / "origin.git"
        repo_base.clonar(self.project, origen=self.tpl_project)
        repo_base.clonar(self.origin, origen=self.tpl_origin)
        repo_base.configurar_remote(self.project, str(self.origin))
        self.remote = self.tpl_remote
        self.main_old = self.tpl_main_old
        self.assertNotEqual(self.main_old, self.remote)
        # El checkout de main efectivamente está registrado como worktree de main.
        self.assertIn("branch refs/heads/main",
                      self._ejecutar(self.project, "worktree", "list", "--porcelain").stdout)

    def _main_local(self):
        return self._ejecutar(self.project, "rev-parse", "refs/heads/main").stdout.strip()

    def test_avanza_con_directorio_sin_seguimiento_y_lo_deja_intacto(self):
        """Rojo sin el fix: `?? .codex/` no frena el avance y no se toca."""
        codigo = self.project / ".codex"
        codigo.mkdir()
        (codigo / "config.toml").write_text("config del dueño\n")
        self.assertIn("?? .codex/", self._ejecutar(self.project, "status", "--porcelain").stdout)

        nucleo._avanzar_main(str(self.project), self.remote)

        self.assertEqual(self._main_local(), self.remote)
        self.assertEqual((codigo / "config.toml").read_text(), "config del dueño\n")
        self.assertIn("?? .codex/", self._ejecutar(self.project, "status", "--porcelain").stdout)

    def test_archivo_con_seguimiento_modificado_sigue_rechazando(self):
        """Nada más cambia: un cambio con seguimiento bloquea como hoy."""
        (self.project / "base.txt").write_text("edición del dueño\n")

        with self.assertRaisesRegex(ValueError, "main está en uso por un checkout con cambios"):
            nucleo._avanzar_main(str(self.project), self.remote)

        self.assertEqual(self._main_local(), self.main_old)
        self.assertEqual((self.project / "base.txt").read_text(), "edición del dueño\n")

    def test_archivo_sin_seguimiento_que_el_avance_crearia_falla_y_no_pierde_nada(self):
        """El `merge --ff-only` se niega: propaga el error de git y conserva el archivo."""
        (self.project / "nuevo.txt").write_text("contenido del dueño\n")

        with self.assertRaises(ValueError) as ctx:
            nucleo._avanzar_main(str(self.project), self.remote)

        mensaje = str(ctx.exception)
        self.assertIn("nuevo.txt", mensaje)
        self.assertIn("untracked working tree files would be overwritten", mensaje)
        self.assertEqual((self.project / "nuevo.txt").read_text(), "contenido del dueño\n")
        self.assertEqual(self._main_local(), self.main_old)


if __name__ == "__main__":
    unittest.main()
