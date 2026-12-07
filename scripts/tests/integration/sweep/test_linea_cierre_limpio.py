"""Candados de LINEA-CIERRE-LIMPIO: un solo retiro, sin base y barrido (el punto 4, lanzar, en relay-request/tests/lineas_limpia.rs).

Doble de git en repo temporal: registro `closed` con rama y worktree vivos,
línea sincronizada con base vieja y rama huérfana. Nada de fixtures productivos.
"""
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

from worktree import lines as lineas
import sweep.sweep as barrido
import repo_base
from integracion import integracion
from worktree_fixture import lento  # noqa: E402


@integracion
@lento('git real: worktrees, ramas y merge en repos temporales con bare')
class LineaCierreLimpioTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="linea-cierre-limpio-plantilla-")
        base = Path(cls.tmp_plantilla.name).resolve()
        repo = base / "repo"
        bare = base / "origin.git"
        repo_base.clonar(repo)
        repo_base.escribir_config(repo, "[user]\n\temail = t@t\n\tname = t\n")
        (repo / "f").write_text("base\n")
        repo_base.ejecutar(repo, "add", "f")
        repo_base.ejecutar(repo, "commit", "-qm", "base")
        subprocess.run(["git", "init", "-q", "--bare", str(bare)],
                       check=True, capture_output=True)
        repo_base.configurar_remote(repo, str(bare))
        repo_base.ejecutar(repo, "push", "-q", "origin", "main")
        repo_base.ejecutar(repo, "fetch", "-q", "origin")
        cls.tpl_repo = repo
        cls.tpl_bare = bare

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name).resolve()
        self.repo = self.base / "repo"
        self.bare = self.base / "origin.git"
        repo_base.clonar(self.repo, origen=self.tpl_repo)
        repo_base.clonar(self.bare, origen=self.tpl_bare)
        repo_base.configurar_remote(self.repo, str(self.bare))
        self.root = self.base / "inbox"
        self.gestion = self.base / "gestion"
        (self.root / ".lineas").mkdir(parents=True)
        (self.root / ".lanzar").mkdir()
        self.gestion.mkdir()

    def tearDown(self):
        self.tmp.cleanup()

    def ejecuta_git(self, *args, env=None):
        """Git del fixture, nunca llamado `git` desde el cuerpo de un test (T1)."""
        return subprocess.run(["git", "-C", str(self.repo), *args], check=True,
                              text=True, capture_output=True, env=env).stdout.strip()

    def git_en(self, directorio, *args):
        """Git en el worktree de la línea, fuera del cuerpo del test (T1)."""
        return subprocess.run(["git", "-C", str(directorio), *args], check=True,
                              text=True, capture_output=True)

    def git_bare(self, *args):
        """Git sobre el bare del fixture, fuera del cuerpo del test (T1)."""
        return subprocess.run(["git", "--git-dir", str(self.bare), *args], check=True,
                              text=True, capture_output=True)

    def line(self, name, **extra):
        data = {"linea": name, "project": str(self.repo),
                "branch": f"pm/{name}", "directory": str(self.base / f"linea-{name}"),
                "base": self.ejecuta_git("rev-parse", "refs/heads/main"),
                "gestion": str(self.gestion)}
        data.update(extra)
        (self.root / ".lineas" / f"{name}.json").write_text(json.dumps(data))
        return data

    def worktree_linea(self, name, locked=True):
        """Worktree real de la línea, con marcador como el que deja `linea abrir`."""
        reg = json.loads((self.root / ".lineas" / f"{name}.json").read_text())
        directory = reg["directory"]
        Path(directory).parent.mkdir(parents=True, exist_ok=True)
        self.ejecuta_git("worktree", "add", "-b", reg["branch"], directory, "main")
        if locked:
            self.ejecuta_git("worktree", "lock", "--reason", "línea abierta pendiente de su PR", directory)
        gd = (Path(directory) / ".git").read_text().strip()
        assert gd.startswith("gitdir: ")
        gitdir = Path(gd[len("gitdir: "):])
        if not gitdir.is_absolute():
            gitdir = (Path(directory) / gitdir).resolve()
        (gitdir / "scrum-dev.json").write_text(json.dumps(
            {"branch": reg["branch"], "directory": str(Path(directory).resolve())},
            ensure_ascii=False, indent=2) + "\n")
        return reg

    def commit_vacio(self, subject, fecha=None):
        env = None
        if fecha is not None:
            env = dict(os.environ, GIT_AUTHOR_DATE=fecha, GIT_COMMITTER_DATE=fecha)
        self.ejecuta_git("commit", "--allow-empty", "-qm", subject, env=env)
        return self.ejecuta_git("rev-parse", "HEAD")

    # Punto 3: una rama `pm/x` sin registro aparece en el aviso del barrido.
    def test_barrido_avisa_rama_huerfana(self):
        self.ejecuta_git("branch", "pm/x", "main")
        restos = barrido.restos_de_lineas(str(self.root), str(self.repo))
        huerfanas = [r for r in restos if "pm/x" in r]
        self.assertEqual(len(huerfanas), 1)
        self.assertIn("sin registro", huerfanas[0])
        self.assertIn("branch -D", huerfanas[0])

    # Punto 3: línea inactiva con rama viva la recoge el fondo, sin avisar.
    def test_barrido_avisa_abierta_quieta_sin_propios(self):
        vieja = "2020-01-01T00:00:00+00:00"
        self.commit_vacio("base vieja", fecha=vieja)
        # El barrido compara contra origin/main, no contra el main local: publica
        # la base para que la línea "Sincroniza … con main" no parezca propia.
        self.ejecuta_git("push", "-q", "origin", "main")
        self.line("quieta")
        reg_path = self.root / ".lineas/quieta.json"
        viejo = time.time() - 4 * 86400
        os.utime(reg_path, (viejo, viejo))
        self.ejecuta_git("checkout", "-qb", "pm/quieta")
        self.commit_vacio("Sincroniza pm/quieta con main abc", fecha=vieja)
        self.ejecuta_git("checkout", "-q", "main")
        self.ejecuta_git("branch", "pm/ocupada", "main")
        restos = barrido.restos_de_lineas(str(self.root), str(self.repo))
        mias = [r for r in restos if "quieta" in r]
        self.assertEqual(len(mias), 1)
        self.assertIn("sin commits propios", mias[0])
        self.assertIn("linea descartar", mias[0])

    # Punto 5: cerrar una línea cuya rama remota ya borró GitHub
    # (`delete_branch_on_merge`) termina sin error.
    def test_cerrar_sin_rama_remota_termina_bien(self):
        self.line("cierra")
        reg = self.worktree_linea("cierra")
        self.git_en(reg["directory"], "commit", "--allow-empty",
                    "-qm", "Integra T-1 (x)")
        tip = self.ejecuta_git("rev-parse", "pm/cierra")
        self.ejecuta_git("push", "-q", "origin", "pm/cierra")
        self.ejecuta_git("merge", "-q", "--no-ff", "-m", "Merge pm/cierra", "pm/cierra")
        self.ejecuta_git("push", "-q", "origin", "main")
        merge = self.ejecuta_git("rev-parse", "main")
        # GitHub borra la rama al mergear: sale del servidor sin prune local.
        self.git_bare("update-ref", "-d", "refs/heads/pm/cierra")
        out = lineas.close_line(str(self.root), "cierra", merge,
                                str(self.base / "db.sqlite"))
        self.assertIn("closed", out)
        self.assertEqual(out["sha_final"], tip)
        self.assertEqual(self.ejecuta_git("branch", "--list", "pm/cierra"), "")
        self.assertEqual(self.ejecuta_git("branch", "--list", "archive/*"), "")


if __name__ == "__main__":
    unittest.main()
