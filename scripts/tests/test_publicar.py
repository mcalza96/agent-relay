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
import json
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from integracion import integracion
from pathlib import Path

AQUI = Path(__file__).resolve().parent
SCRIPTS = AQUI.parent
from core.paths import script  # noqa: E402 -- fuente del módulo movido

GH_FALSO = """#!/bin/sh
echo "$@" >> "$FAKE_GH_LOG"
if [ "$1" = "release" ] && [ "$2" = "view" ]; then exit "$FAKE_GH_VIEW_RC"; fi
if [ "$1" = "release" ] && [ "$2" = "create" ]; then exit 0; fi
exit 99
"""


def corre(*argv, cwd=None, env=None, timeout=120):
    return subprocess.run([sys.executable, *argv], capture_output=True,
                          text=True, timeout=timeout, cwd=cwd, env=env)


def git(repo, *args):
    r = subprocess.run(["git", *args], cwd=str(repo), capture_output=True,
                       text=True, timeout=120)
    assert r.returncode == 0, "git %s: %s" % (" ".join(args), r.stderr)
    return r.stdout.strip()


@integracion
class PublicarTest(unittest.TestCase):
    def arma_repo(self, base):
        repo = base / "repo"
        shutil.copytree(str(SCRIPTS), str(repo / "scripts"),
                        ignore=shutil.ignore_patterns("tests", "__pycache__"))
        git(repo, "init", "-q")
        git(repo, "-c", "user.name=t", "-c", "user.email=t@e",
            "add", "scripts")
        git(repo, "-c", "user.name=t", "-c", "user.email=t@e",
            "commit", "-qm", "fixture")
        return repo

    def arma_gh(self, base, view_rc):
        gh = base / "gh"
        gh.write_text(GH_FALSO, encoding="utf-8")
        gh.chmod(gh.stat().st_mode | stat.S_IXUSR)
        log = base / "gh.log"
        log.write_text("", encoding="utf-8")
        env = dict(os.environ, FAKE_GH_LOG=str(log),
                   FAKE_GH_VIEW_RC=str(view_rc))
        return str(gh), env, log

    def en_main(self, repo):
        git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")

    def test_fuera_de_main_rechaza(self):
        with tempfile.TemporaryDirectory(prefix="pub-fuera-") as tmp:
            base = Path(tmp)
            repo = self.arma_repo(base)
            # Sin refs/remotes/origin/main: el commit no está en main.
            gh, env, log = self.arma_gh(base, 1)
            r = corre(str(SCRIPTS / "publicar.py"), "--repo", str(repo),
                      "--gh", gh, "--releases", "prueba/releases", env=env,
                      cwd=repo)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("origin/main", r.stderr)
            self.assertNotIn("create", log.read_text(encoding="utf-8"))

    def test_tag_repetido_rechaza(self):
        with tempfile.TemporaryDirectory(prefix="pub-tag-") as tmp:
            base = Path(tmp)
            repo = self.arma_repo(base)
            self.en_main(repo)
            gh, env, log = self.arma_gh(base, 0)  # view sale 0: ya existe
            r = corre(str(SCRIPTS / "publicar.py"), "--repo", str(repo),
                      "--gh", gh, "--releases", "prueba/releases", env=env,
                      cwd=repo)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("ya existe", r.stderr)
            self.assertNotIn("create", log.read_text(encoding="utf-8"))

    def test_feliz_con_gh_simulado(self):
        with tempfile.TemporaryDirectory(prefix="pub-ok-") as tmp:
            base = Path(tmp)
            repo = self.arma_repo(base)
            self.en_main(repo)
            version = git(repo, "rev-parse", "--short", "HEAD")
            gh, env, log = self.arma_gh(base, 1)
            salida = base / "dist"
            salida.mkdir()
            r = corre(str(SCRIPTS / "publicar.py"), "--repo", str(repo),
                      "--salida", str(salida), "--gh", gh,
                      "--releases", "prueba/releases", env=env, cwd=repo)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn(version, r.stdout)
            pyz = salida / "relay.pyz"
            sha = salida / ("relay-%s-macos.sha256" % version)
            self.assertTrue(pyz.is_file())
            self.assertTrue(sha.is_file())
            import hashlib
            esperado = hashlib.sha256(pyz.read_bytes()).hexdigest()
            self.assertEqual(sha.read_text(encoding="utf-8").strip(),
                             "%s  relay.pyz" % esperado)
            llamadas = log.read_text(encoding="utf-8")
            self.assertIn("create %s" % version, llamadas)
            self.assertIn(str(pyz), llamadas)
            self.assertIn(str(sha), llamadas)
            self.assertIn("prueba/releases", llamadas)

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
            r = corre(str(SCRIPTS / "publicar.py"), "--repo", str(repo),
                      "--gh", gh, "--releases", "prueba/releases", env=env,
                      cwd=repo)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("sucio", r.stderr)
            self.assertNotIn("create", log.read_text(encoding="utf-8"))

    def test_rol_de_buzon_rechaza_antes_de_invocar_gh(self):
        for buzon, rol in (("PM-calidad", "pm"), ("PO", "po")):
            with self.subTest(buzon=buzon), tempfile.TemporaryDirectory(prefix="pub-rol-") as tmp:
                base = Path(tmp)
                repo = self.arma_repo(base)
                self.en_main(repo)
                gh, env, log = self.arma_gh(base, 1)
                env["AGENT_RELAY_BUZON"] = buzon
                r = corre(str(SCRIPTS / "publicar.py"), "--repo", str(repo),
                          "--gh", gh, "--releases", "prueba/releases", env=env,
                          cwd=repo)
                self.assertNotEqual(r.returncode, 0)
                self.assertIn("publicar-solo-dueno (%s, AGENT_RELAY_BUZON)" % rol, r.stderr)
                self.assertEqual(log.read_text(encoding="utf-8"), "")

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
            r = corre(str(SCRIPTS / "publicar.py"), "--repo", str(repo),
                      "--gh", gh, "--releases", "prueba/releases", env=env)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("publicar-solo-dueno (dev, worktree-dev)", r.stderr)
            self.assertEqual(log.read_text(encoding="utf-8"), "")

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
            r = corre(str(SCRIPTS / "publicar.py"), "--repo", str(repo),
                      "--gh", gh, "--releases", "prueba/releases", env=env)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("publicar-solo-dueno (dev, worktree-dev)", r.stderr)
            self.assertEqual(log.read_text(encoding="utf-8"), "")

    def test_relay_publicar_delega(self):
        r = corre(str(SCRIPTS / "relay.py"), "publicar", "--help")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("--releases", r.stdout)

    def test_informe_en_un_solo_lugar(self):
        # DIST-PUBLICAR-R2: el trío release/repo/assets se imprime en un
        # solo lugar (informa()); main() lo llama en ambas ramas.
        src = script("publicar").read_text(encoding="utf-8")
        for frag in ("release: %s", "repo: %s", "assets: %s %s"):
            self.assertEqual(src.count(frag), 1, frag)
        self.assertEqual(src.count("informa("), 3, "def + 2 llamadas")


if __name__ == "__main__":
    unittest.main()
