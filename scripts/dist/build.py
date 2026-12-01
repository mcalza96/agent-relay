#!/usr/bin/env python3
"""Construye `relay.pyz` (zipapp) y su sha256 desde el commit exacto (DIST-BIN).

Solo stdlib. La versión sale del commit (`git rev-parse`), no de un
número a mano; con el árbol sucio se niega (el binario debe describir
exactamente un commit). SKILL.md, references/, templates/ y plugins .js
viajan aparte y legibles (M-3): aquí solo van los .py de scripts/.
"""
from __future__ import annotations

import argparse
import hashlib
import io
import os
import stat
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

from core import paths as _paths  # rutas del paquete movido

sys.path.insert(0, str(_paths.SCRIPTS))
from core.layout import LAYERS  # noqa: E402 -- paquetes que viajan en el pyz
import cli.relay as relay  # noqa: E402 -- exige python3 >= mínimo antes de construir
import harness as puerto  # noqa: E402 -- única fuente de la ruta de adapters

MAIN_SHIM = ('import sys as _sys\n'
             'import relay as _relay\n'
             'if __name__ == "__main__":\n'
             '    _sys.exit(_relay.main())\n')

INTERPRETE = "/usr/bin/env python3"


def corre_git(repo: Path, *args: str) -> str:
    r = subprocess.run(["git", *args], cwd=str(repo), capture_output=True,
                       text=True, timeout=120)
    if r.returncode != 0:
        raise ValueError("git %s falló: %s" % (" ".join(args), r.stderr.strip()))
    return r.stdout.strip()


def prepara(repo: Path) -> tuple[str, str]:
    """(versión corta, sha completo) del commit exacto; falla si está sucio.

    Solo importan los tracked: lo no commiteado no viaja (la etapa sale
    de `git archive HEAD`, no del worktree).
    """
    if not (repo / "scripts" / "relay.py").is_file():
        raise ValueError("%s no es el checkout (falta scripts/relay.py)" % repo)
    if corre_git(repo, "status", "--porcelain", "--untracked-files=no"):
        raise ValueError("árbol sucio en %s: commitea antes de construir" % repo)
    return (corre_git(repo, "rev-parse", "--short", "HEAD"),
            corre_git(repo, "rev-parse", "HEAD"))


def vuelca_commit(repo: Path, etapa: Path) -> None:
    """Copia del commit exacto la raíz, `dw/`, los `LAYERS` y `adapters/*/`.

    No entran tests/ ni suciedad: la etapa sale de `git archive HEAD`. Un repo
    fixture que solo commiteó `scripts/` toma los adapters del checkout que
    construye el binario, así el pyz queda cerrado también en ese caso.
    """
    permitidas = set(LAYERS) | {"dw"}
    nombre_adapters = os.path.basename(puerto._dir_adapters())
    checkout = _paths.REPO
    fuente_adapters = repo if (repo / nombre_adapters).is_dir() else checkout
    for base_repo, raiz, dest_prefix, subdirs in (
            (repo, "scripts", etapa, permitidas),
            (fuente_adapters, nombre_adapters, etapa / nombre_adapters, None)):
        r = subprocess.run(["git", "archive", "HEAD", "--", raiz],
                           cwd=str(base_repo), capture_output=True, timeout=120)
        if r.returncode != 0:
            raise ValueError("git archive falló: " + r.stderr.decode()[-500:])
        with tarfile.open(fileobj=io.BytesIO(r.stdout), mode="r:") as tf:
            for miembro in tf.getmembers():
                prefijo = raiz + "/"
                if not miembro.name.startswith(prefijo):
                    continue
                base = miembro.name[len(prefijo):]
                if not miembro.isfile() or not base.endswith(".py"):
                    continue
                partes = base.split("/")
                ocultos = partes if subdirs is None else partes[1:]
                if any(p.startswith(".") or p == "__pycache__" for p in ocultos):
                    continue
                if subdirs is not None and len(partes) > 1 and partes[0] not in subdirs:
                    continue
                if subdirs is None and len(partes) < 2:
                    continue
                destino = dest_prefix.joinpath(*partes)
                destino.parent.mkdir(parents=True, exist_ok=True)
                extraido = tf.extractfile(miembro)
                if extraido is not None:
                    destino.write_bytes(extraido.read())


def revisa_rutas_fijas(etapa: Path) -> list[str]:
    """Archivos con rutas de un home fijas (el patrón se arma por partes para
    no dejarlo fijo en esta misma fuente)."""
    patrones = [os.sep + "Users" + os.sep, os.sep + "home" + os.sep]
    mal = []
    for path in sorted(etapa.glob("*.py")) + sorted((etapa / "dw").glob("*.py")):
        try:
            texto = path.read_text(encoding="utf-8")
        except OSError:
            continue
        if any(p in texto for p in patrones):
            mal.append(path.name)
    return mal


def construye(repo: Path, salida: Path) -> tuple[Path, Path, str, str]:
    """Arma relay.pyz + sha256 en salida; devuelve (pyz, sha, versión, head)."""
    version, head = prepara(repo)
    with tempfile.TemporaryDirectory(prefix="relay-build-") as tmp:
        etapa = Path(tmp) / "src"
        etapa.mkdir()
        vuelca_commit(repo, etapa)
        (etapa / "__main__.py").write_text(MAIN_SHIM, encoding="utf-8")
        mal = revisa_rutas_fijas(etapa)
        if mal:
            raise ValueError("rutas fijas del dueño en: " + ", ".join(mal))
        pyz = salida / "relay.pyz"
        r = subprocess.run([sys.executable, "-m", "zipapp", str(etapa),
                            "-o", str(pyz), "-p", INTERPRETE],
                           capture_output=True, text=True, timeout=300)
        if r.returncode != 0:
            raise ValueError("zipapp falló: " + r.stderr.strip())
        pyz.chmod(pyz.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        digest = hashlib.sha256(pyz.read_bytes()).hexdigest()
        sha = salida / ("relay-%s-macos.sha256" % version)
        sha.write_text("%s  relay.pyz\n" % digest, encoding="utf-8")
    return pyz, sha, version, head


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="relay build", description=__doc__)
    ap.add_argument("--salida", default=None,
                    help="dir donde deja relay.pyz y el .sha256 (por defecto, ./dist del checkout)")
    ap.add_argument("--repo", default=None,
                    help="checkout a empaquetar (por defecto, el de este archivo)")
    args = ap.parse_args(argv)
    base = _paths.SCRIPTS
    if args.repo:
        repo = Path(args.repo).resolve()
    elif base.is_file():
        print("relay build: corre desde el checkout, no desde relay.pyz",
              file=sys.stderr)
        return 1
    else:
        repo = base.parent
    salida = Path(args.salida).resolve() if args.salida else repo / "dist"
    salida.mkdir(parents=True, exist_ok=True)
    try:
        pyz, sha, version, head = construye(repo, salida)
    except ValueError as exc:
        print("relay build: error: %s" % exc, file=sys.stderr)
        return 1
    print("relay.pyz: %s" % pyz)
    print("sha256: %s" % sha)
    print("versión: %s (commit %s)" % (version, head))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
