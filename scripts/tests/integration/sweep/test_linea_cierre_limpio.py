"""Candados de LINEA-CIERRE-LIMPIO: un solo retiro, sin base, barrido y lanzar.

Doble de git en repo temporal: registro `closed` con rama y worktree vivos,
línea sincronizada con base vieja, rama huérfana y línea con commit de un
ticket `dropped`. Nada de fixtures productivos.
"""
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

from worktree import lines as lineas
import sweep.sweep as barrido
import messaging.mailbox as inbox
import launcher.launch as lanzar
import worktree.engine as motor
import repo_base
from worktree import close as dw_cierre; from worktree import state as nucleo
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

    def refs_remotas(self):
        """Refs del bare del fixture, fuera del cuerpo del test (T1)."""
        out = subprocess.run(["git", "ls-remote", str(self.bare), "refs/heads/archive/*"],
                             text=True, capture_output=True)
        return out.stdout.strip()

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

    def fila_status(self, ticket, estado):
        epic = self.gestion / "epic-x"
        epic.mkdir(parents=True, exist_ok=True)
        (epic / "STATUS.md").write_text(
            "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n"
            f"| {ticket} test | ejecutable | — | {estado} | dev | — | 2026-11-24 |\n")

    # Punto 1: un solo retiro. Registro `closed` con rama y worktree vivos:
    # `descartar` los retira, no rechaza (rojo sin el fix: «no está abierta»).
    def test_descartar_completa_retiro_de_cerrada(self):
        reg = self.line("repost", closed=self.ejecuta_git("rev-parse", "main"),
                        cerrados=[], sin_integrar=[])
        self.worktree_linea("repost")
        self.assertNotEqual(self.ejecuta_git("branch", "--list", "pm/repost"), "")
        out = lineas.discard_line(str(self.root), "repost", "retiro de restos")
        self.assertEqual(out["motivo"], "retiro de restos")
        self.assertEqual(self.ejecuta_git("branch", "--list", "pm/repost"), "")
        self.assertFalse(Path(reg["directory"]).exists())
        self.assertIn("sha_final", json.loads((self.root / ".lineas/repost.json").read_text()))

    # Punto 1: retiro a medias con registro open (rama viva, worktree ausente):
    # el siguiente `descartar` lo completa en vez de fallar por la base.
    def test_descartar_completa_retiro_a_medias(self):
        self.line("repost")
        self.ejecuta_git("branch", "pm/repost", "main")
        out = lineas.discard_line(str(self.root), "repost", "completa")
        self.assertEqual(out["motivo"], "completa")
        self.assertEqual(self.ejecuta_git("branch", "--list", "pm/repost"), "")

    # Punto 2: `descartar` de una línea sincronizada funciona aunque la base
    # del registro ya no sea la de la rama.
    def test_descartar_linea_sincronizada(self):
        self.line("repost")
        reg = self.worktree_linea("repost")
        (self.repo / "g").write_text("nuevo\n")
        self.ejecuta_git("add", "g")
        self.ejecuta_git("commit", "-qm", "avance en main")
        self.ejecuta_git("fetch", "-q", "origin")
        self.assertNotEqual(json.loads((self.root / ".lineas/repost.json").read_text())["base"],
                            self.ejecuta_git("rev-parse", "refs/heads/main"))
        self.git_en(reg["directory"], "merge", "--no-ff", "-m",
                    "Sincroniza pm/repost con main", "main")
        out = lineas.discard_line(str(self.root), "repost", "sincronizada")
        self.assertEqual(out["motivo"], "sincronizada")
        self.assertEqual(self.ejecuta_git("branch", "--list", "pm/repost"), "")
        self.assertFalse(Path(reg["directory"]).exists())
        # Borra, no archiva: ningún ref archive/* y el SHA queda en el registro.
        self.assertEqual(self.ejecuta_git("branch", "--list", "archive/*"), "")
        self.assertIn("sha_final", out)
        self.assertEqual(json.loads((self.root / ".lineas/repost.json").read_text())["sha_final"],
                         out["sha_final"])

    # Punto 3: una rama `pm/x` sin registro aparece en el aviso del barrido.
    def test_barrido_avisa_rama_huerfana(self):
        self.ejecuta_git("branch", "pm/x", "main")
        restos = barrido.restos_de_lineas(str(self.root), str(self.repo))
        huerfanas = [r for r in restos if "pm/x" in r]
        self.assertEqual(len(huerfanas), 1)
        self.assertIn("sin registro", huerfanas[0])
        self.assertIn("branch -D", huerfanas[0])

    # Punto 3: línea inactiva con rama viva la recoge el fondo, sin avisar.
    def test_barrido_avisa_cerrada_con_restos(self):
        self.line("vieja", closed=self.ejecuta_git("rev-parse", "main"),
                  cerrados=[], sin_integrar=[])
        self.ejecuta_git("checkout", "-qb", "pm/vieja")
        self.commit_vacio("propio de la vieja")
        self.ejecuta_git("checkout", "-q", "main")
        self.ejecuta_git("merge", "-q", "--no-ff", "-m", "Merge pm/vieja", "pm/vieja")
        self.ejecuta_git("push", "-q", "origin", "main")
        self.assertEqual(barrido.restos_de_lineas(str(self.root), str(self.repo)), [])
        # La línea integrada la retoma el reconciliador, no el barrido.
        pid = "VIEJA--PM-x--001"
        entrada = {"id": pid, "project": str(self.repo), "branch": "pm/vieja",
                   "base": self.ejecuta_git("rev-parse", "main~1"), "gestion": str(self.gestion),
                   "directory": str(self.base / "linea-vieja"), "session": "s-vieja"}
        inbox.write_request(str(self.root / ".lanzar" / f"{pid}.delivery"),
                            dict(entrada, status="delivered", linea="vieja",
                                 commit=self.ejecuta_git("rev-parse", "pm/vieja")))
        with mock.patch.object(nucleo, "_entry", side_effect=lambda root, rid: dict(entrada)), \
                mock.patch.object(nucleo, "_idle", return_value=None), \
                mock.patch.object(dw_cierre, "_entry", return_value=entrada), \
                mock.patch.object(dw_cierre, "_idle", return_value=None), \
                mock.patch("worktree.engine_integrate.aplica", return_value=False):
            motor.avanzar(str(self.root))
        resultado = json.loads((self.root / ".lanzar" / f"{pid}.delivery").read_text())
        self.assertEqual(resultado["status"], "closed", resultado)
        self.assertEqual(self.ejecuta_git("branch", "--list", "pm/vieja"), "")

    # Punto 3: registro open quieto sin commits propios sobre main.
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

    # Punto 5: descartar no crea ninguna ref `archive/*` (local ni remota)
    # y deja el SHA en el registro.
    def test_descartar_no_crea_archive_y_guarda_sha(self):
        self.line("repost")
        reg = self.worktree_linea("repost")
        self.git_en(reg["directory"], "commit", "--allow-empty",
                    "-qm", "avance de la linea")
        head = self.ejecuta_git("rev-parse", "pm/repost")
        out = lineas.discard_line(str(self.root), "repost", "borra sin archivar")
        self.assertEqual(out["motivo"], "borra sin archivar")
        self.assertEqual(out["sha_final"], head)
        self.assertEqual(self.ejecuta_git("branch", "--list", "archive/*"), "")
        remotas = self.refs_remotas()
        self.assertEqual(remotas, "")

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

    # Punto 4: `lanzar` sobre una línea con un commit de un ticket `dropped`
    # fuera de main rechaza con el comando para descartar.
    def test_lanzar_rechaza_linea_con_ticket_dropped(self):
        self.fila_status("T-VIEJO", "dropped 2026-11-20 (sin salida)")
        self.line("heredada")
        self.ejecuta_git("checkout", "-qb", "pm/heredada")
        self.commit_vacio("Integra T-VIEJO (T-VIEJO--PM-x--001)")
        self.ejecuta_git("checkout", "-q", "main")
        with self.assertRaisesRegex(ValueError, r"linea descartar.*--linea heredada"):
            lanzar.exigir_linea_para_lanzar(str(self.root), "heredada")

    # Punto 4: línea limpia (solo sincronizaciones) deja lanzar.
    def test_lanzar_acepta_linea_limpia(self):
        self.line("limpia")
        self.ejecuta_git("checkout", "-qb", "pm/limpia")
        self.commit_vacio("Sincroniza pm/limpia con main abc")
        self.ejecuta_git("checkout", "-q", "main")
        self.assertEqual(lanzar.exigir_linea_para_lanzar(str(self.root), "limpia")["linea"],
                         "limpia")


if __name__ == "__main__":
    unittest.main()
