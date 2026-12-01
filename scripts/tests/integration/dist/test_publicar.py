"""Candados DIST-PUBLICAR (dueño 2026-11-20): `relay publicar` crea el release.

1. Commit fuera de origin/main → rechazo, sin llamar a `release create`.
2. Tag repetido → rechazo, sin llamar a `release create`.
3. Caso feliz con `gh` simulado: crea el release con tag = versión del
   binario y assets = relay.pyz + .sha256 (el sha256 coincide).
4. Árbol sucio → rechazo.

Nada toca la red: el `gh` es un shell simulado y el repo de releases se
pasa con --releases. `relay publicar` también delega desde relay.py.
"""
import os
import contextlib
import io
import json
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

from integracion import integracion
from worktree_fixture import lento
from pathlib import Path

AQUI = Path(__file__).resolve().parents[2]
SCRIPTS = AQUI.parent
from core.paths import script  # noqa: E402 -- fuente del módulo movido
from dist import publish  # noqa: E402 -- el hijo `publicar.py` es su puente

GH_FALSO = """#!/bin/sh
echo "$@" >> "$FAKE_GH_LOG"
if [ "$1" = "release" ] && [ "$2" = "view" ]; then exit "$FAKE_GH_VIEW_RC"; fi
if [ "$1" = "release" ] && [ "$2" = "create" ]; then exit 0; fi
exit 99
"""


def en_proceso(*argv, repo=None, env=None):
    """Corre dist.publish.main(argv) en proceso con cwd, entorno y salida aislados.

    Devuelve (rc, stdout, stderr). Equivale al hijo `python3 publicar.py ...`
    (el puente llama a este mismo main con el mismo argv y código): misma
    validación, mismo gh simulado y mismos artefactos, sin intérprete nuevo.
    El cwd se fija en el repo como en el hijo (`cwd=repo`).
    La identidad de sesión NO se hereda del ambiente (IDENTIDAD-NO-SE-HEREDA,
    como `harness.entorno_sin_sesiones`): el buzón del corredor (PM/PO que
    corre la suite) no firma por el código bajo prueba; sin marca vale dueño
    interactivo. Solo vale la fijada explícito en `env`.
    """
    viejo_cwd = os.getcwd()
    sal, err = io.StringIO(), io.StringIO()
    if repo is not None:
        os.chdir(str(repo))
    try:
        with contextlib.redirect_stdout(sal), contextlib.redirect_stderr(err):
            if env:
                with mock.patch.dict(os.environ, env):
                    if "AGENT_RELAY_BUZON" not in env:
                        os.environ.pop("AGENT_RELAY_BUZON", None)
                    rc = publish.main(list(argv))
            else:
                rc = publish.main(list(argv))
    finally:
        if repo is not None:
            os.chdir(viejo_cwd)
    return (rc if isinstance(rc, int) else 0), sal.getvalue(), err.getvalue()


def corre(*argv, cwd=None, env=None, timeout=120):
    return subprocess.run([sys.executable, *argv], capture_output=True,
                          text=True, timeout=timeout, cwd=cwd, env=env)


def corre_git(repo, *args):
    r = subprocess.run(["git", *args], cwd=str(repo), capture_output=True,
                       text=True, timeout=120)
    assert r.returncode == 0, "git %s: %s" % (" ".join(args), r.stderr)
    return r.stdout.strip()


@integracion
class PublicarTest(unittest.TestCase):
    """El repo de cada test nace de una plantilla construida una vez por clase.

    La plantilla trae `scripts/` commiteado (lo que arma_repo hacía por test:
    copytree + git init/add/commit). Cada test copia la plantilla a su propio
    temporal y la muta a gusto (sucio, tag, worktree-dev…): la plantilla nunca
    se toca tras construirse, así que compartirla no acopla tests y ahorra un
    git init/add/commit por test. Solo el testigo de delegación usa hijo.
    """

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="pub-plantilla-")
        base = Path(cls._tmp.name)
        repo = base / "repo"
        shutil.copytree(str(SCRIPTS), str(repo / "scripts"),
                        ignore=shutil.ignore_patterns("tests", "__pycache__"))
        corre_git(repo, "-c", "gc.auto=0", "-c", "maintenance.auto=false",
            "init", "-q")
        corre_git(repo, "-c", "user.name=t", "-c", "user.email=t@e",
            "add", "scripts")
        corre_git(repo, "-c", "gc.auto=0", "-c", "maintenance.auto=false",
            "-c", "user.name=t", "-c", "user.email=t@e",
            "commit", "-qm", "fixture")
        cls.plantilla = repo

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def arma_repo(self, base):
        repo = base / "repo"
        shutil.copytree(str(self.plantilla), str(repo))
        return repo

    def arma_gh(self, base, view_rc):
        gh = base / "gh"
        gh.write_text(GH_FALSO, encoding="utf-8")
        gh.chmod(gh.stat().st_mode | stat.S_IXUSR)
        log = base / "gh.log"
        log.write_text("", encoding="utf-8")
        env = dict(os.environ, FAKE_GH_LOG=str(log),
                   FAKE_GH_VIEW_RC=str(view_rc))
        # La identidad ambiente (PM/PO que corre la suite) no entra al entorno
        # del código bajo prueba: exige_dueno la leería y el feliz saldría rojo
        # sin que nada cambie en dist/ (PUBLICAR-ROJO-INTERMITENTE). Solo vale
        # la fijada explícito después (test_rol_de_buzon_...); `en_proceso`
        # además borra el resto ambiente que `patch.dict` fusionaría.
        env.pop("AGENT_RELAY_BUZON", None)
        return str(gh), env, log

    def en_main(self, repo):
        corre_git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")

    @lento("repo de plantilla y gh simulado en subproceso")
    def test_fuera_de_main_rechaza(self):
        with tempfile.TemporaryDirectory(prefix="pub-fuera-") as tmp:
            base = Path(tmp)
            repo = self.arma_repo(base)
            # Sin refs/remotes/origin/main: el commit no está en main.
            gh, env, log = self.arma_gh(base, 1)
            rc, _, err = en_proceso("--repo", str(repo), "--gh", gh,
                                    "--releases", "prueba/releases",
                                    env=env, repo=repo)
            self.assertNotEqual(rc, 0)
            self.assertIn("origin/main", err)
            self.assertNotIn("create", log.read_text(encoding="utf-8"))

    @lento("repo de plantilla y gh simulado en subproceso")
    def test_tag_repetido_rechaza(self):
        with tempfile.TemporaryDirectory(prefix="pub-tag-") as tmp:
            base = Path(tmp)
            repo = self.arma_repo(base)
            self.en_main(repo)
            gh, env, log = self.arma_gh(base, 0)  # view sale 0: ya existe
            rc, _, err = en_proceso("--repo", str(repo), "--gh", gh,
                                    "--releases", "prueba/releases",
                                    env=env, repo=repo)
            self.assertNotEqual(rc, 0)
            self.assertIn("ya existe", err)
            self.assertNotIn("create", log.read_text(encoding="utf-8"))

    def corre_feliz(self, base):
        """Flujo feliz contra el repo copiado: (version, salida, rc, out, err, llamadas)."""
        repo = self.arma_repo(base)
        self.en_main(repo)
        version = corre_git(repo, "rev-parse", "--short", "HEAD")
        gh, env, log = self.arma_gh(base, 1)
        salida = base / "dist"
        salida.mkdir()
        rc, stdout, err = en_proceso("--repo", str(repo), "--salida", str(salida),
                                     "--gh", gh, "--releases", "prueba/releases",
                                     env=env, repo=repo)
        return version, salida, rc, stdout, err, log.read_text(encoding="utf-8")

    @lento("build del .pyz y gh simulado con subprocesos")
    def test_feliz_con_gh_simulado(self):
        with tempfile.TemporaryDirectory(prefix="pub-ok-") as tmp:
            version, salida, rc, stdout, err, llamadas = self.corre_feliz(Path(tmp))
            self.assertEqual(rc, 0, err)
            self.assertIn(version, stdout)
            pyz = salida / "relay.pyz"
            sha = salida / ("relay-%s-macos.sha256" % version)
            self.assertTrue(pyz.is_file())
            self.assertTrue(sha.is_file())
            import hashlib
            esperado = hashlib.sha256(pyz.read_bytes()).hexdigest()
            self.assertEqual(sha.read_text(encoding="utf-8").strip(),
                             "%s  relay.pyz" % esperado)
            self.assertIn("create %s" % version, llamadas)
            self.assertIn(str(pyz), llamadas)
            self.assertIn(str(sha), llamadas)
            self.assertIn("prueba/releases", llamadas)

    @lento("build del .pyz y gh simulado con subprocesos")
    def test_feliz_ignora_buzon_ambiente_heredado(self):
        """El buzón ambiente no firma por el código (PUBLICAR-ROJO-INTERMITENTE).

        La suite corre con el AGENT_RELAY_BUZON de quien la lanza (PM/PO); ese
        valor no entra al entorno del código bajo prueba (arma_gh lo quita y
        en_proceso borra el resto que `patch.dict` fusionaría). En la base este
        test sale rojo (bloqueado: publicar-solo-dueno); con el fix pasa.
        """
        for buzon in ("PM-urgencias", "PO"):
            with self.subTest(buzon=buzon):
                with tempfile.TemporaryDirectory(prefix="pub-ok-ambiente-") as tmp:
                    with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
                        version, salida, rc, out, err, llamadas = self.corre_feliz(Path(tmp))
                    self.assertEqual(rc, 0, err)
                    self.assertIn("create %s" % version, llamadas)
                    self.assertTrue((salida / "relay.pyz").is_file())

    @lento("repo de plantilla y gh simulado en subproceso")
    def test_sucio_rechaza(self):
        with tempfile.TemporaryDirectory(prefix="pub-sucio-") as tmp:
            base = Path(tmp)
            repo = self.arma_repo(base)
            self.en_main(repo)
            (repo / "scripts" / "relay.py").write_text(
                (repo / "scripts" / "relay.py").read_text(
                    encoding="utf-8") + "\n",
                encoding="utf-8")
            gh, env, log = self.arma_gh(base, 1)
            rc, _, err = en_proceso("--repo", str(repo), "--gh", gh,
                                    "--releases", "prueba/releases",
                                    env=env, repo=repo)
            self.assertNotEqual(rc, 0)
            self.assertIn("sucio", err)
            self.assertNotIn("create", log.read_text(encoding="utf-8"))

    @lento("repo de plantilla y gh simulado en subproceso")
    def test_rol_de_buzon_rechaza_antes_de_invocar_gh(self):
        for buzon, rol in (("PM-calidad", "pm"), ("PO", "po")):
            with self.subTest(buzon=buzon), tempfile.TemporaryDirectory(prefix="pub-rol-") as tmp:
                base = Path(tmp)
                repo = self.arma_repo(base)
                self.en_main(repo)
                gh, env, log = self.arma_gh(base, 1)
                env["AGENT_RELAY_BUZON"] = buzon
                rc, _, err = en_proceso("--repo", str(repo), "--gh", gh,
                                        "--releases", "prueba/releases",
                                        env=env, repo=repo)
                self.assertNotEqual(rc, 0)
                self.assertIn("publicar-solo-dueno (%s, AGENT_RELAY_BUZON)" % rol, err)
                self.assertEqual(log.read_text(encoding="utf-8"), "")

    @lento("repo de plantilla y gh simulado en subproceso")
    def test_worktree_dev_rechaza_antes_de_invocar_gh(self):
        with tempfile.TemporaryDirectory(prefix="pub-dev-") as tmp:
            base = Path(tmp)
            repo = self.arma_repo(base)
            gitdir = base / "gitdir"
            gitdir.mkdir()
            shutil.rmtree(repo / ".git")
            (repo / ".git").write_text("gitdir: %s\n" % gitdir, encoding="utf-8")
            (gitdir / "scrum-dev.json").write_text(
                '{"directory": %s}' % json.dumps(str(repo.resolve())), encoding="utf-8")
            gh, env, log = self.arma_gh(base, 1)
            rc, _, err = en_proceso("--repo", str(repo), "--gh", gh,
                                    "--releases", "prueba/releases",
                                    env=env, repo=repo)
            self.assertNotEqual(rc, 0)
            self.assertIn("publicar-solo-dueno (dev, worktree-dev)", err)
            self.assertEqual(log.read_text(encoding="utf-8"), "")

    @lento("repo de plantilla y gh simulado en subproceso")
    def test_marcador_worktree_inconsistente_rechaza_antes_de_invocar_gh(self):
        with tempfile.TemporaryDirectory(prefix="pub-dev-inconsistente-") as tmp:
            base = Path(tmp)
            repo = self.arma_repo(base)
            gitdir = base / "gitdir"
            gitdir.mkdir()
            shutil.rmtree(repo / ".git")
            (repo / ".git").write_text("gitdir: %s\n" % gitdir, encoding="utf-8")
            (gitdir / "scrum-dev.json").write_text(
                '{"directory": %s}' % json.dumps(str(repo / "otro-checkout")),
                encoding="utf-8")
            gh, env, log = self.arma_gh(base, 1)
            rc, _, err = en_proceso("--repo", str(repo), "--gh", gh,
                                    "--releases", "prueba/releases",
                                    env=env, repo=repo)
            self.assertNotEqual(rc, 0)
            self.assertIn("publicar-solo-dueno (dev, worktree-dev)", err)
            self.assertEqual(log.read_text(encoding="utf-8"), "")

    @lento("lanza relay.py --help en un subproceso")
    def test_relay_publicar_delega(self):
        r = corre(str(SCRIPTS / "cli/relay.py"), "publicar", "--help")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("--releases", r.stdout)

    @lento("grupo integración dist/publicar: lee fuentes del checkout")
    def test_informe_en_un_solo_lugar(self):
        # DIST-PUBLICAR-R2: el trío release/repo/assets se imprime en un
        # solo lugar (informa()); main() lo llama en ambas ramas.
        src = script("publicar").read_text(encoding="utf-8")
        for frag in ("release: %s", "repo: %s", "assets: %s %s"):
            self.assertEqual(src.count(frag), 1, frag)
        self.assertEqual(src.count("informa("), 3, "def + 2 llamadas")


if __name__ == "__main__":
    unittest.main()


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )
