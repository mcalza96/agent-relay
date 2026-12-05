#!/usr/bin/env python3
"""Actualiza el binario relay.pyz desde agent-relay-releases (DIST-UPDATE).

Solo stdlib. `relay update` descarga con `gh release download` desde
`mcalza96/agent-relay-releases` con la sesión de `gh` del usuario (sin
`.env` ni token); verifica el sha256 antes de instalar y, si coincide,
reemplaza de una vez (escribe aparte y renombra) guardando el anterior
en `<destino>.anterior`. `relay update --rollback` restaura el anterior
(sin tocar la red). Solo a mano: ningún chequeo automático al correr
`relay` (este módulo no se importa desde ningún otro flujo).

Respaldo solo donde no hay `gh`: token fine-grained de solo lectura del
repo de releases, leído de la variable de entorno
`AGENT_RELAY_RELEASES_TOKEN` (nunca se escribe en un archivo del
proyecto). Si el sha no coincide o no hay acceso, no toca nada.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # RELAY-PY-PATH: scripts/ before core, not via PYTHONPATH
from core import paths as _paths  # rutas del paquete movido
from core import receipt_contract

import cli.relay as relay  # noqa: E402 -- exige python3 >= mínimo antes de actualizar

RELEASES = "mcalza96/agent-relay-releases"
TOKEN_ENV = "AGENT_RELAY_RELEASES_TOKEN"
API = "https://api.github.com"


def corre(cmd: list[str], cwd: Path | None = None,
          env: dict | None = None) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(cmd, capture_output=True, text=True,
                              timeout=120,
                              cwd=str(cwd) if cwd is not None else None,
                              env=env)
    except FileNotFoundError:
        raise ValueError("no se encontró %s en el PATH" % cmd[0])


def hay_gh(gh: str) -> bool:
    return shutil.which(gh) is not None


def _es_falta_acceso(salida: str) -> bool:
    texto = salida.lower()
    return any(marca in texto for marca in
               ("auth", "login", "401", "403", "404", "not found",
                "sin acceso", "denied", "could not resolve",
                "no se pudo resolver"))


def ultimo_tag_gh(gh: str, releases: str) -> str:
    """Tag del último release; ValueError con el motivo (acceso u otro)."""
    r = corre([gh, "release", "view", "--repo", releases,
               "--json", "tagName", "-q", ".tagName"])
    if r.returncode != 0:
        detalle = (r.stderr or r.stdout).strip()
        if _es_falta_acceso(detalle):
            raise ValueError(
                "sin acceso al repo %s con gh (%s): corre `gh auth login` "
                "con una cuenta colaboradora de solo lectura, o pide "
                "acceso al dueño; sin cambios" % (releases, detalle))
        raise ValueError("gh release view falló: %s; sin cambios" % detalle)
    tag = r.stdout.strip()
    if not tag:
        raise ValueError("gh no devolvió ningún tag en %s "
                         "(¿hay releases?); sin cambios" % releases)
    return tag


def descarga_gh(gh: str, releases: str, tag: str,
                tmp: Path) -> tuple[Path, Path]:
    """Baja relay.pyz + .sha256 del tag a tmp; ValueError si falla."""
    r = corre([gh, "release", "download", tag, "--repo", releases,
               "--pattern", "relay.pyz", "--pattern", "*.sha256",
               "--dir", str(tmp)])
    if r.returncode != 0:
        detalle = (r.stderr or r.stdout).strip()
        if _es_falta_acceso(detalle):
            raise ValueError(
                "sin acceso al repo %s con gh (%s): corre `gh auth login` "
                "con una cuenta colaboradora de solo lectura, o pide "
                "acceso al dueño; sin cambios" % (releases, detalle))
        raise ValueError("gh release download falló: %s; sin cambios"
                         % detalle)
    pyz = tmp / "relay.pyz"
    shas = sorted(tmp.glob("*.sha256"))
    if not pyz.is_file() or not shas:
        raise ValueError("la descarga no trajo relay.pyz + .sha256 "
                         "(tag %s); sin cambios" % tag)
    return pyz, shas[0]


class _SinAuthEnRedirect(urllib.request.HTTPRedirectHandler):
    """No reenvía Authorization al cambiar de host (descarga firmada)."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        pedido = super().redirect_request(req, fp, code, msg, headers,
                                          newurl)
        if pedido is None:
            return None
        viejo = urllib.parse.urlparse(req.full_url).hostname
        nuevo = urllib.parse.urlparse(pedido.full_url).hostname
        if viejo != nuevo:
            for nombre in list(pedido.headers):
                if nombre.lower() == "authorization":
                    del pedido.headers[nombre]
            try:
                pedido.remove_header("Authorization")
            except KeyError:
                pass
        return pedido


def _http_get(url: str, token: str | None,
              accept: str = "application/vnd.github+json") -> bytes:
    """GET con el token solo en el header; nunca en un archivo."""
    cabeceras = {"Accept": accept,
                 "X-GitHub-Api-Version": "2022-11-28",
                 "User-Agent": "agent-relay-update"}
    if token:
        cabeceras["Authorization"] = "Bearer " + token
    pedido = urllib.request.Request(url, headers=cabeceras)
    abridor = urllib.request.build_opener(_SinAuthEnRedirect)
    try:
        with abridor.open(pedido, timeout=60) as respuesta:
            return respuesta.read()
    except Exception as exc:
        raise ValueError("descarga con token falló (%s); sin cambios" % exc)


def descarga_token(releases: str, token: str, tmp: Path,
                   api: str = API) -> tuple[Path, Path, str]:
    """Baja relay.pyz + .sha256 del último release vía API con token."""
    try:
        datos = json.loads(_http_get(
            "%s/repos/%s/releases/latest" % (api, releases), token))
        tag = datos["tag_name"]
        urls = {a["name"]: a["url"]
                for a in datos.get("assets", [])}
        pyz_url = urls.get("relay.pyz")
        sha_url = next((u for n, u in urls.items() if n.endswith(".sha256")),
                       None)
        if not pyz_url or not sha_url:
            raise KeyError("assets")
    except (ValueError, KeyError, TypeError) as exc:
        raise ValueError("el release no trae relay.pyz + .sha256 "
                         "(¿token sin acceso a %s?): %s; sin cambios"
                         % (releases, exc))
    pyz = tmp / "relay.pyz"
    pyz.write_bytes(_http_get(pyz_url, token,
                              accept="application/octet-stream"))
    sha = tmp / "relay.sha256"
    sha.write_bytes(_http_get(sha_url, token,
                              accept="application/octet-stream"))
    return pyz, sha, tag


def esperado_sha(sha: Path) -> str:
    """Digest esperado según el .sha256 (`<hex>  relay.pyz`)."""
    try:
        primero = sha.read_text(encoding="utf-8").split()[0]
    except (OSError, IndexError):
        raise ValueError("el .sha256 %s viene vacío o ilegible; "
                         "sin cambios" % sha.name)
    if len(primero) != 64 or any(c not in "0123456789abcdefABCDEF"
                                 for c in primero):
        raise ValueError("el .sha256 %s no trae un sha256 válido; "
                         "sin cambios" % sha.name)
    return primero.lower()


def verifica(pyz: Path, sha: Path) -> None:
    """ValueError si el sha256 no coincide (no toca nada instalado)."""
    esperado = esperado_sha(sha)
    real = hashlib.sha256(pyz.read_bytes()).hexdigest()
    if real != esperado:
        raise ValueError("sha256 no coincide (esperado %s, real %s): "
                         "no se instala nada" % (esperado, real))


def anterior_de(destino: Path) -> Path:
    return destino.with_name(destino.name + ".anterior")


def instala(pyz_nuevo: Path, destino: Path) -> bool:
    """Reemplazo atómico; guarda el anterior. Devuelve si había previo."""
    destino.parent.mkdir(parents=True, exist_ok=True)
    aparte = destino.with_name(destino.name + ".nuevo")
    try:
        shutil.copyfile(pyz_nuevo, aparte)
        aparte.chmod(aparte.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP
                     | stat.S_IXOTH)
        previo = destino.is_file()
        if previo:
            shutil.copy2(destino, anterior_de(destino))
        os.replace(aparte, destino)
        return previo
    finally:
        try:
            aparte.unlink()
        except OSError:
            pass


def restaura(destino: Path) -> None:
    """Rollback atómico: intercambia destino y .anterior."""
    anterior = anterior_de(destino)
    if not anterior.is_file():
        raise ValueError("no hay versión anterior guardada en %s: "
                         "nada que revertir" % anterior)
    aparte = destino.with_name(destino.name + ".nuevo")
    actual = destino.with_name(destino.name + ".actual")
    try:
        shutil.copyfile(anterior, aparte)
        shutil.copymode(anterior, aparte)
        os.replace(destino, actual)
        os.replace(aparte, destino)
        os.replace(actual, anterior)
    finally:
        for resto in (aparte, actual):
            try:
                resto.unlink()
            except OSError:
                pass


def destino_implicito() -> Path | None:
    """El .pyz que contiene a este relay, o None desde el checkout."""
    pyz = relay._pyz()
    return pyz if pyz is not None else None


def actualizar(destino: Path, gh: str = "gh", releases: str = RELEASES,
               token: str | None = None) -> str:
    """Descarga, verifica e instala; devuelve el tag. Sin red en rollback."""
    with tempfile.TemporaryDirectory(prefix="relay-update-") as tmp:
        tmpdir = Path(tmp)
        if hay_gh(gh):
            tag = ultimo_tag_gh(gh, releases)
            pyz, sha = descarga_gh(gh, releases, tag, tmpdir)
        elif token:
            pyz, sha, tag = descarga_token(releases, token, tmpdir)
        else:
            raise ValueError(
                "sin gh en el PATH ni %s: instala gh con sesión "
                "(`gh auth login`) o exporta %s con un token "
                "fine-grained de solo lectura del repo %s; "
                "sin cambios" % (TOKEN_ENV, TOKEN_ENV, releases))
        verifica(pyz, sha)
        instala(pyz, destino)
    receipt_contract.asegurar_driver_registros(str(destino.parent))
    return tag


def resuelve_destino(explicito: str | None) -> Path:
    if explicito:
        return Path(explicito).resolve()
    implicito = destino_implicito()
    if implicito is None:
        raise ValueError("corre desde el checkout, no desde relay.pyz: "
                         "pasa --destino RUTA con el relay.pyz instalado")
    return implicito


def regenerar_plist(reconciliar=None, en_suite=None) -> str | None:
    """Regenera el plist de una instalación existente al actualizar (alcance 4).

    ESTRUCTURA-ENTRADAS-RELAY: un plist viejo sigue ejecutando `barrido.py`
    por ruta después del fast-forward; reconciliar lo reescribe a
    `relay.py barrido`. Bajo la suite no se toca ni launchd ni ~/Library; los
    dobles permiten probar la llamada sin efectos.
    """
    if reconciliar is None:
        import core.projects as proyectos
        reconciliar = proyectos.reconciliar_fondo
    if en_suite is None:
        from core import config
        en_suite = config.en_suite
    if en_suite():
        return None
    return reconciliar()


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="relay update", description=__doc__)
    ap.add_argument("--destino", default=None,
                    help="relay.pyz a reemplazar (por defecto, el .pyz en "
                         "uso; desde el checkout es obligatorio)")
    ap.add_argument("--releases", default=RELEASES,
                    help="repo de releases (por defecto, %s)" % RELEASES)
    ap.add_argument("--gh", default="gh",
                    help="binario gh a usar (tests: un simulado)")
    ap.add_argument("--token-env", default=TOKEN_ENV,
                    help="variable con el token de respaldo, solo si no "
                         "hay gh (por defecto, %s)" % TOKEN_ENV)
    ap.add_argument("--rollback", action="store_true",
                    help="restaura la versión anterior guardada, sin red")
    args = ap.parse_args(argv)
    try:
        destino = resuelve_destino(args.destino)
        if args.rollback:
            restaura(destino)
            print("rollback: %s vuelve a la versión anterior" % destino)
            return 0
        token = os.environ.get(args.token_env, "") or None
        tag = actualizar(destino, gh=args.gh, releases=args.releases,
                         token=token)
        regenerar_plist()
    except ValueError as exc:
        print("relay update: error: %s" % exc, file=sys.stderr)
        return 1
    print("update: %s ahora es %s" % (destino, tag))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
