"""Candados DIST-UPDATE (dueño 2026-11-20): `relay update` instala el binario.

1. Sha256 distinto → no instala y el binario anterior queda intacto
   (sin archivo `.anterior` nuevo).
2. Caso feliz con `gh` simulado: instala la versión nueva y guarda la
   anterior en `<destino>.anterior`.
3. Primera instalación (sin destino previo): instala sin exigir anterior.
4. `relay update --rollback` vuelve a la anterior (sin tocar la red).
5. `--rollback` sin anterior guardada → rechazo claro.
6. Sin acceso al repo (el `gh` falla con 404) → error claro, sin cambios.
7. Sin `gh` ni token de respaldo → error claro, sin cambios.
8. Respaldo con token (sin `gh`): instala igual, verificando sha256,
   usando el campo `url` del asset con `Accept: application/octet-stream`.
8b. Al seguir la redirección a la descarga firmada, `Authorization`
   no viaja a otro host.
9. `relay update --help` delega desde relay.py.

Nada toca la red: el `gh` es un shell simulado y el token usa un
`_http_get` remendado en proceso.
"""
import hashlib
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

# r2 (rojo-sin-fix): el descubrimiento por ruta mete los paquetes `dist` de
# tests en sys.path y tapan el namespace `dist` de scripts/, del que `install`
# reexporta. Restauramos las rutas reales antes de importar produccion; bajo
# `discover -s scripts/tests` este bloque no cambia nada.
sys.modules.pop("dist", None)
sys.path[:] = [p for p in sys.path if not p.endswith(("/dist", "/integration", "/unit"))]
_RAIZ_TESTS = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, _RAIZ_TESTS)                   # scripts/tests -> integracion
sys.path.insert(0, os.path.dirname(_RAIZ_TESTS))  # scripts -> dist.install

from integracion import integracion
from worktree_fixture import lento
from pathlib import Path

AQUI = Path(__file__).resolve().parents[2]
SCRIPTS = AQUI.parent

sys.path.insert(0, str(SCRIPTS))
import update  # noqa: E402

GH_FALSO = """#!/bin/sh
echo "$@" >> "$FAKE_GH_LOG"
if [ "$1" = "release" ] && [ "$2" = "view" ]; then
  if [ "$FAKE_GH_VIEW_RC" != "0" ]; then echo "$FAKE_GH_VIEW_ERR" >&2; exit "$FAKE_GH_VIEW_RC"; fi
  echo "$FAKE_GH_VIEW_TAG"
  exit 0
fi
if [ "$1" = "release" ] && [ "$2" = "download" ]; then
  if [ "$FAKE_GH_DL_RC" != "0" ]; then echo "$FAKE_GH_DL_ERR" >&2; exit "$FAKE_GH_DL_RC"; fi
  dir="."
  prev=""
  for a in "$@"; do
    if [ "$prev" = "--dir" ]; then dir="$a"; fi
    prev="$a"
  done
  cp "$FAKE_GH_ASSETS"/relay.pyz "$dir"/relay.pyz
  cp "$FAKE_GH_ASSETS"/*.sha256 "$dir"/
  exit 0
fi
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
class UpdateTest(unittest.TestCase):
    def arma_gh(self, base, view_rc="0", dl_rc="0",
                view_err="", dl_err="", tag="abc1234"):
        gh = base / "gh"
        gh.write_text(GH_FALSO, encoding="utf-8")
        gh.chmod(gh.stat().st_mode | stat.S_IXUSR)
        log = base / "gh.log"
        log.write_text("", encoding="utf-8")
        env = dict(os.environ, FAKE_GH_LOG=str(log),
                   FAKE_GH_VIEW_RC=view_rc, FAKE_GH_DL_RC=dl_rc,
                   FAKE_GH_VIEW_ERR=view_err, FAKE_GH_DL_ERR=dl_err,
                   FAKE_GH_VIEW_TAG=tag)
        env.pop(update.TOKEN_ENV, None)
        return str(gh), env, log

    def arma_activos(self, base, contenido=b"relay-nuevo"):
        act = base / "activos"
        act.mkdir()
        (act / "relay.pyz").write_bytes(contenido)
        digest = hashlib.sha256(contenido).hexdigest()
        (act / ("relay-%s-macos.sha256" % "abc1234")).write_text(
            "%s  relay.pyz\n" % digest, encoding="utf-8")
        env_extra = {"FAKE_GH_ASSETS": str(act)}
        return act, env_extra

    def base_update(self, base, destino_viejo=b"relay-viejo"):
        gh, env, log = self.arma_gh(base)
        act, extra = self.arma_activos(base)
        env.update(extra)
        destino = base / "bin" / "relay.pyz"
        destino.parent.mkdir()
        destino.write_bytes(destino_viejo)
        return gh, env, log, destino

    @lento("lanza update.py con gh simulado en subproceso")
    def test_sha_distinto_no_instala(self):
        with tempfile.TemporaryDirectory(prefix="upd-malo-") as tmp:
            base = Path(tmp)
            gh, env, log, destino = self.base_update(base)
            act = Path(env["FAKE_GH_ASSETS"])
            (act / "relay.pyz").write_bytes(b"otro-contenido")
            r = corre(str(SCRIPTS / "update.py"), "--destino", str(destino),
                      "--gh", gh, "--releases", "prueba/releases", env=env)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("sha256", r.stderr)
            self.assertEqual(destino.read_bytes(), b"relay-viejo")
            self.assertFalse(Path(str(destino) + ".anterior").exists())

    @lento("lanza update.py con gh simulado en subproceso")
    def test_feliz_instala_y_guarda_anterior(self):
        with tempfile.TemporaryDirectory(prefix="upd-ok-") as tmp:
            base = Path(tmp)
            gh, env, log, destino = self.base_update(base)
            r = corre(str(SCRIPTS / "update.py"), "--destino", str(destino),
                      "--gh", gh, "--releases", "prueba/releases", env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("abc1234", r.stdout)
            self.assertEqual(destino.read_bytes(), b"relay-nuevo")
            self.assertEqual(
                Path(str(destino) + ".anterior").read_bytes(),
                b"relay-viejo")
            self.assertIn("download", log.read_text(encoding="utf-8"))

    @lento("lanza update.py con gh simulado en subproceso")
    def test_primera_instalacion_sin_previo(self):
        with tempfile.TemporaryDirectory(prefix="upd-nuevo-") as tmp:
            base = Path(tmp)
            gh, env, log = self.arma_gh(base)
            act, extra = self.arma_activos(base)
            env.update(extra)
            destino = base / "bin" / "relay.pyz"
            destino.parent.mkdir()
            r = corre(str(SCRIPTS / "update.py"), "--destino", str(destino),
                      "--gh", gh, "--releases", "prueba/releases", env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(destino.read_bytes(), b"relay-nuevo")
            self.assertFalse(Path(str(destino) + ".anterior").exists())

    @lento("lanza update.py con gh simulado en subproceso")
    def test_rollback_vuelve_sin_red(self):
        with tempfile.TemporaryDirectory(prefix="upd-rb-") as tmp:
            base = Path(tmp)
            gh, env, log, destino = self.base_update(base)
            r = corre(str(SCRIPTS / "update.py"), "--destino", str(destino),
                      "--gh", gh, "--releases", "prueba/releases", env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            # --rollback no necesita gh: binario inexistente igual funciona.
            r = corre(str(SCRIPTS / "update.py"), "--rollback",
                      "--destino", str(destino),
                      "--gh", str(base / "no-existe-gh"), env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(destino.read_bytes(), b"relay-viejo")

    @lento("lanza update.py --rollback en subproceso")
    def test_rollback_sin_anterior_rechaza(self):
        with tempfile.TemporaryDirectory(prefix="upd-rbno-") as tmp:
            base = Path(tmp)
            destino = base / "relay.pyz"
            destino.write_bytes(b"solo")
            r = corre(str(SCRIPTS / "update.py"), "--rollback",
                      "--destino", str(destino),
                      "--gh", str(base / "no-existe-gh"))
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("anterior", r.stderr)
            self.assertEqual(destino.read_bytes(), b"solo")

    @lento("lanza update.py con gh simulado en subproceso")
    def test_sin_acceso_error_claro_sin_cambios(self):
        with tempfile.TemporaryDirectory(prefix="upd-403-") as tmp:
            base = Path(tmp)
            gh, env, log = self.arma_gh(
                base, dl_rc="1",
                dl_err="HTTP 404: Not Found - repositorio o release "
                       "inexistente, o sin acceso")
            destino = base / "relay.pyz"
            destino.write_bytes(b"relay-viejo")
            env["FAKE_GH_ASSETS"] = str(base)
            r = corre(str(SCRIPTS / "update.py"), "--destino", str(destino),
                      "--gh", gh, "--releases", "prueba/releases", env=env)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("acceso", r.stderr)
            self.assertIn("gh auth login", r.stderr)
            self.assertEqual(destino.read_bytes(), b"relay-viejo")
            self.assertFalse(Path(str(destino) + ".anterior").exists())

    @lento("lanza update.py sin gh en subproceso")
    def test_sin_gh_ni_token_error_claro(self):
        with tempfile.TemporaryDirectory(prefix="upd-nogh-") as tmp:
            base = Path(tmp)
            destino = base / "relay.pyz"
            destino.write_bytes(b"relay-viejo")
            env = dict(os.environ)
            env.pop(update.TOKEN_ENV, None)
            r = corre(str(SCRIPTS / "update.py"), "--destino", str(destino),
                      "--gh", str(base / "no-existe-gh"),
                      "--releases", "prueba/releases", env=env)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn(update.TOKEN_ENV, r.stderr)
            self.assertEqual(destino.read_bytes(), b"relay-viejo")

    @lento("instala con _http_get doblado sobre el filesystem")
    def test_respaldo_con_token_sin_gh(self):
        with tempfile.TemporaryDirectory(prefix="upd-tok-") as tmp:
            base = Path(tmp)
            contenido = b"relay-por-token"
            digest = hashlib.sha256(contenido).hexdigest()
            tag = "def5678"
            consultas = []

            def falso_get(url, _token, accept="application/vnd.github+json"):
                consultas.append((url, accept))
                if url.endswith("/releases/latest"):
                    import json
                    return json.dumps({
                        "tag_name": tag,
                        "assets": [
                            {"name": "relay.pyz",
                             "url": "https://api.github.com/x/relay.pyz"},
                            {"name": "relay-%s-macos.sha256" % tag,
                             "url": "https://api.github.com/x/sha"},
                        ]}).encode("utf-8")
                if url.endswith("/relay.pyz"):
                    return contenido
                return ("%s  relay.pyz\n" % digest).encode("utf-8")

            real = update._http_get
            update._http_get = falso_get
            try:
                destino = base / "relay.pyz"
                destino.write_bytes(b"relay-viejo")
                rc = update.actualizar(
                    destino, gh=str(base / "no-existe-gh"),
                    releases="prueba/releases",
                    token="tok-secreto-de-prueba")
            finally:
                update._http_get = real
            self.assertEqual(rc, tag)
            self.assertEqual(destino.read_bytes(), contenido)
            self.assertEqual(
                Path(str(destino) + ".anterior").read_bytes(),
                b"relay-viejo")
            por_url = dict(consultas)
            self.assertTrue(any("releases/latest" in u for u in por_url))
            self.assertEqual(por_url["https://api.github.com/x/relay.pyz"],
                             "application/octet-stream")
            self.assertEqual(por_url["https://api.github.com/x/sha"],
                             "application/octet-stream")

    @lento("grupo integración dist/update: redirección HTTP simulada")
    def test_respaldo_token_no_reenvia_auth_en_redirect(self):
        import urllib.request as urlrequest
        toma = update._SinAuthEnRedirect()
        origen = urlrequest.Request(
            "https://api.github.com/repos/a/b/releases/assets/1",
            headers={"Authorization": "Bearer tok"})
        firmada = toma.redirect_request(
            origen, None, 302, "Found", {},
            "https://objects.githubusercontent.com/firmado?x=1")
        self.assertIsNotNone(firmada)
        self.assertIsNone(firmada.get_header("Authorization"))
        misma = toma.redirect_request(
            origen, None, 302, "Found", {},
            "https://api.github.com/otra-ruta")
        self.assertEqual(misma.get_header("Authorization"), "Bearer tok")

    @lento("lanza relay.py --help en un subproceso")
    def test_relay_update_delega(self):
        r = corre(str(SCRIPTS / "relay.py"), "update", "--help")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("--rollback", r.stdout)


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
