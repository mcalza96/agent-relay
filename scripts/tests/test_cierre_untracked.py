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

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw import nucleo  # noqa: E402
from integracion import integracion  # noqa: E402


@integracion
class CierreUntrackedTest(unittest.TestCase):
    @staticmethod
    def _git(repo, *args, check=True):
        return subprocess.run(
            ["git", "-C", str(repo), *args], check=check, capture_output=True, text=True)

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name).resolve()
        self.project = self.base / "proj"
        self.origin = self.base / "origin.git"

        subprocess.run(["git", "init", "-q", "--bare", str(self.origin)],
                       check=True, capture_output=True)
        self.project.mkdir()
        self._git(self.project, "init", "-qb", "main")
        self._git(self.project, "config", "user.name", "Fixture")
        self._git(self.project, "config", "user.email", "fixture@example.invalid")
        (self.project / "base.txt").write_text("base\n")
        self._git(self.project, "add", ".")
        self._git(self.project, "commit", "-qm", "A")
        self._git(self.project, "remote", "add", "origin", str(self.origin))
        self._git(self.project, "push", "-q", "origin", "main")

        # Un commit B en rama lateral adelanta origin/main; el main local se queda en A.
        # Así el checkout de main (/proj) está atrasado y es el que `_avanzar_main` debe avanzar.
        self.avance = self.base / "avance"
        self._git(self.project, "worktree", "add", "-qb", "avance", str(self.avance), "main")
        (self.avance / "nuevo.txt").write_text("del remoto\n")
        self._git(self.avance, "add", ".")
        self._git(self.avance, "commit", "-qm", "B")
        self._git(self.avance, "push", "-q", "origin", "avance:main")
        self._git(self.project, "fetch", "-q", "origin", "main")
        self.remote = self._git(self.project, "rev-parse", "refs/remotes/origin/main").stdout.strip()
        self.main_old = self._git(self.project, "rev-parse", "refs/heads/main").stdout.strip()
        self.assertNotEqual(self.main_old, self.remote)
        # El checkout de main efectivamente está registrado como worktree de main.
        self.assertIn("branch refs/heads/main",
                      self._git(self.project, "worktree", "list", "--porcelain").stdout)

    def _main_local(self):
        return self._git(self.project, "rev-parse", "refs/heads/main").stdout.strip()

    def test_avanza_con_directorio_sin_seguimiento_y_lo_deja_intacto(self):
        """Rojo sin el fix: `?? .codex/` no frena el avance y no se toca."""
        codigo = self.project / ".codex"
        codigo.mkdir()
        (codigo / "config.toml").write_text("config del dueño\n")
        self.assertIn("?? .codex/", self._git(self.project, "status", "--porcelain").stdout)

        nucleo._avanzar_main(str(self.project), self.remote)

        self.assertEqual(self._main_local(), self.remote)
        self.assertEqual((codigo / "config.toml").read_text(), "config del dueño\n")
        self.assertIn("?? .codex/", self._git(self.project, "status", "--porcelain").stdout)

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
