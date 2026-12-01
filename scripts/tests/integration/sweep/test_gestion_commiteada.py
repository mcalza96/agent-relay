"""GESTION-COMMITEADA: la gestión nunca acumula cambios sin commitear.

Candados con git real en repos temporales (clase de integración): el punto
único `gestion.commitear`, `status.py marcar`, el barrido, `index.lock` y dos
commitear concurrentes sobre rutas distintas.
"""
import contextlib
import io
import os
import subprocess
import sys
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import sweep.sweep as barrido  # noqa: E402
import core.config as gestion  # noqa: E402
import board.status as status  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CABECERA = "| Ticket | Title | State | Updated |\n|---|---|---|---|\n"
FILA = "| T-1 demo | — | — | pending | — | — | 2026-11-01 |\n"


def _git(raiz, *args):
    """git real en el temporal; fallo = error de candado, no silencio."""
    done = subprocess.run(["git", "-C", raiz, *args], capture_output=True, text=True)
    if done.returncode:
        raise AssertionError(f"git {args} falló en {raiz}: {done.stderr}")
    return done.stdout.strip()


@salta_en_rapido
@lento('git real en repos temporales: commitear, lock, concurrencia y barrido')
class GestionCommiteadaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gr = os.path.join(self.tmp.name, "gestion")
        os.makedirs(self.gr)
        env = mock.patch.dict(os.environ, {"SCRUM_GESTION": self.gr})
        env.start()
        self.addCleanup(env.stop)
        _git(self.gr, "init", "-q", "-b", "main")
        _git(self.gr, "config", "user.name", "GESTION-COMMITEADA")
        _git(self.gr, "config", "user.email", "gestion@test.local")
        with open(os.path.join(self.gr, ".gitignore"), "w", encoding="utf-8") as f:
            f.write("inbox/\n.sesiones/\n")
        os.makedirs(os.path.join(self.gr, "inbox"))

    def _estado(self):
        """Estado del repo del fixture, nunca en el cuerpo del test (T1)."""
        return _git(self.gr, "status", "--porcelain")

    def _base(self, archivos):
        for nombre, contenido in archivos.items():
            ruta = os.path.join(self.gr, nombre)
            os.makedirs(os.path.dirname(ruta), exist_ok=True)
            with open(ruta, "w", encoding="utf-8") as f:
                f.write(contenido)
        _git(self.gr, "add", "-A")
        _git(self.gr, "commit", "-qm", "base")
        self.assertEqual(self._estado(), "")

    def _nombres(self, sha):
        return _git(self.gr, "show", "--format=", "--name-only", sha).splitlines()

    def test_commitear_solo_commitea_las_rutas_dadas(self):
        self._base({"a.txt": "a\n", "b.txt": "b\n"})
        for nombre in ("a.txt", "b.txt"):
            with open(os.path.join(self.gr, nombre), "a", encoding="utf-8") as f:
                f.write(f"cambio {nombre}\n")
        sha = gestion.commitear(self.gr, ["a.txt"], "solo a")
        self.assertTrue(sha)
        self.assertIn("b.txt", self._estado())
        self.assertEqual(self._nombres(sha), ["a.txt"])

    def test_commitear_acepta_archivo_nuevo_y_borrado(self):
        self._base({"a.txt": "a\n", "borrar.txt": "x\n"})
        os.remove(os.path.join(self.gr, "borrar.txt"))
        with open(os.path.join(self.gr, "nuevo.txt"), "w", encoding="utf-8") as f:
            f.write("nuevo\n")
        sha = gestion.commitear(self.gr, ["nuevo.txt", "borrar.txt"], "nuevo y borrado")
        self.assertTrue(sha)
        self.assertCountEqual(self._nombres(sha), ["nuevo.txt", "borrar.txt"])
        self.assertEqual(self._estado(), "")

    def test_marcar_commitea_la_fila_en_el_acto(self):
        self._base({"epic-x/STATUS.md": CABECERA + FILA})
        status.marcar(self.gr, "T-1", "deferred", hoy="2026-11-24")
        self.assertEqual(self._estado(), "")
        self.assertIn("epic-x/STATUS.md", self._nombres("HEAD"))

    def test_barrido_commitea_prompt_y_ticket_sin_tocar_ignorado(self):
        self._base({"epic-x/STATUS.md": CABECERA + FILA})
        app = os.path.join(self.tmp.name, "app")
        os.makedirs(os.path.join(app, ".git"))
        os.makedirs(os.path.join(self.gr, ".sesiones"))
        prompt = os.path.join(self.gr, "epic-x", "prompts", "T-2.md")
        os.makedirs(os.path.dirname(prompt), exist_ok=True)
        with open(prompt, "w", encoding="utf-8") as f:
            f.write("TO: dev-GESTION-COMMITEADA\ntarea\n")
        with open(os.path.join(self.gr, "epic-x", "STATUS.md"), "a", encoding="utf-8") as f:
            f.write("| T-2 otra | — | — | pending | — | — | 2026-11-01 |\n")
        # Lo ignorado (inbox, .sesiones) cambia en la misma pasada y NO se commitea.
        with open(os.path.join(self.gr, "inbox", "PM-x.md"), "w", encoding="utf-8") as f:
            f.write("[aviso] no commitear\n")
        with open(os.path.join(self.gr, ".sesiones", "reap.json"), "w", encoding="utf-8") as f:
            f.write("{}")

        parches = [
            mock.patch.object(barrido.wake_nucleo, "repo_arg", side_effect=lambda p: p),
            mock.patch.object(barrido.pm_sessions, "registry", return_value={}),
            mock.patch.object(barrido.inbox, "pause", return_value=None),
            mock.patch.object(barrido, "_sincronizar_skill", return_value=[]),
            mock.patch.object(barrido, "_avisar_restos", return_value=[]),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

        salidas = barrido.barrer(app)
        self.assertTrue(any(s.startswith("gestion:") for s in salidas))
        self.assertEqual(self._estado(), "")
        nombres = self._nombres("HEAD")
        self.assertIn("epic-x/prompts/T-2.md", nombres)
        self.assertIn("epic-x/STATUS.md", nombres)
        self.assertFalse(any(n.startswith("inbox/") or n.startswith(".sesiones/")
                             for n in nombres))

    def test_index_lock_reintenta_y_si_no_logra_no_lanza(self):
        self._base({"a.txt": "a\n"})
        with open(os.path.join(self.gr, "a.txt"), "a", encoding="utf-8") as f:
            f.write("cambio\n")
        lock = os.path.join(self.gr, ".git", "index.lock")
        with open(lock, "w", encoding="utf-8"):
            pass
        llamadas = []
        original = gestion._corre_git

        def contar(raiz, *args):
            llamadas.append(args)
            return original(raiz, *args)

        with (mock.patch.object(gestion, "_corre_git", side_effect=contar),
              mock.patch.object(gestion, "COMMIT_ESPERA_S", 0.001),
              contextlib.redirect_stderr(io.StringIO())):
            self.assertIsNone(gestion.commitear(self.gr, ["a.txt"], "con lock"))
        self.assertGreaterEqual(len(llamadas), 2)  # reintentó, no abandonó al primer fallo
        self.assertIn("a.txt", self._estado())
        log = os.path.join(self.gr, "inbox", gestion.LOG_COMMIT)
        self.assertTrue(os.path.isfile(log))
        with open(log, encoding="utf-8") as f:
            self.assertIn("commitear:", f.read())

        os.remove(lock)
        self.assertTrue(gestion.commitear(self.gr, ["a.txt"], "sin lock"))
        self.assertEqual(self._estado(), "")

    def test_dos_commitear_concurrentes_no_se_pisan_ni_arrastran_ajenas(self):
        self._base({"a.txt": "a\n", "b.txt": "b\n"})
        for nombre in ("a.txt", "b.txt"):
            with open(os.path.join(self.gr, nombre), "a", encoding="utf-8") as f:
                f.write(f"cambio {nombre}\n")
        pedidos = [(self.gr, ["a.txt"], "commit a"),
                   (self.gr, ["b.txt"], "commit b")]
        with ThreadPoolExecutor(max_workers=2) as pool:
            shas = list(pool.map(lambda p: gestion.commitear(*p), pedidos))
        self.assertTrue(all(shas), shas)
        self.assertEqual(self._estado(), "")
        por_commit = [self._nombres(sha) for sha in shas]
        self.assertTrue(all(len(n) == 1 for n in por_commit), por_commit)
        self.assertCountEqual([n[0] for n in por_commit], ["a.txt", "b.txt"])


class ChoqueDeRefTest(unittest.TestCase):
    def test_choque_de_ref_head_se_reintenta_y_no_pierde_el_commit(self):
        # GESTION-COMMIT-FLOCK: «cannot lock ref 'HEAD'» (otro commit movió HEAD) devolvía None
        # al primer intento y el commit se perdía en silencio (G-670). Git simulado, sin procesos.
        commits = []

        def git(raiz, *args):
            if args[0] == "rev-parse":
                return 0, os.path.join(raiz, ".git") + "\n", ""
            if args[0] == "commit":
                commits.append(args)
                if len(commits) == 1:
                    return 128, "", "fatal: cannot lock ref 'HEAD': is at 4a91415 but expected 606aff1"
                return 0, "[main 1234abc] tras choque\n", ""
            return 0, "", ""

        with tempfile.TemporaryDirectory() as raiz:
            os.mkdir(os.path.join(raiz, ".git"))
            with (mock.patch.object(gestion, "_corre_git", side_effect=git),
                  mock.patch.object(gestion, "COMMIT_ESPERA_S", 0)):
                self.assertEqual(gestion.commitear(raiz, ["a.txt"], "tras choque"), "1234abc")
        self.assertEqual(len(commits), 2)


if __name__ == "__main__":
    unittest.main()
