#!/usr/bin/env python3
"""Publica el binario como release en agent-relay-releases (DIST-PUBLICAR).

Puente RUST-92-DIST: la publicación vive en el binario `relay`
(`relay dist publish`, crate `relay-dist`, op `dist.publish`); este módulo
conserva el CLI y los nombres que sus llamadores usan (`publicar`,
`informa`, `rol_sesion`).

La publica solo el dueño (o `mergear`, si se automatiza): dev, PM y PO no
publican. Crea el release con `gh release create` en el repo de releases:
tag = versión del binario (short sha de `build.prepara`), assets =
relay.pyz + su .sha256.

Se niega si el árbol está sucio, si el commit no está en `origin/main`
o si el tag ya existe. No toca la red salvo el `gh` que invoca.
"""
from __future__ import annotations

import argparse
import os
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # RELAY-PY-PATH: scripts/ antes que core
from core import paths as _paths  # noqa: E402 -- raíz del checkout movido
from core import rust_puente  # noqa: E402 -- la publicación vive en el binario

sys.path.insert(0, str(_paths.SCRIPTS))
import cli.dev_worktree as dev_worktree  # noqa: E402 -- identidad central del worktree
import core.roles as roles  # noqa: E402 -- buzón del rol PO-TECNICO

RELEASES = "mcalza96/agent-relay-releases"


def rol_sesion(repo: Path) -> tuple[str | None, str | None]:
    """Resuelve la identidad vigente igual que el guard: worktree dev o buzón.

    Una sesión sin marca de relay es el dueño interactivo, que conserva permiso.
    """
    for checkout in {repo.resolve(), Path.cwd().resolve()}:
        try:
            if dev_worktree.metadata(str(checkout)):
                return "dev", "worktree-dev"
        except ValueError:
            return "dev", "worktree-dev"
        except OSError:
            pass
    buzon = os.environ.get("AGENT_RELAY_BUZON", "").strip()
    if buzon == roles.po(repo):
        return "po", "AGENT_RELAY_BUZON"
    if roles.es_pm(buzon, repo):
        return "pm", "AGENT_RELAY_BUZON"
    return None, None


def publicar(repo: Path, salida: Path, gh: str = "gh",
             releases: str = RELEASES, notas: str | None = None,
             ) -> tuple[str, Path, Path]:
    """Construye y crea el release; devuelve (tag, pyz, sha).

    Lanza ValueError con el motivo del rechazo (árbol sucio, fuera de
    main, tag repetido, fallo de gh).
    """
    rol, detalle = rol_sesion(repo)
    carga: dict = {"repo": str(repo), "salida": str(salida), "gh": gh,
                   "releases": releases, "notas": notas or "",
                   "rol": rol or "", "detalle": detalle or "",
                   "respaldo": str(_paths.REPO)}
    try:
        respuesta = rust_puente.llamar("dist publish", {"op": "dist.publish", **carga})
    except RuntimeError as exc:
        raise ValueError(str(exc)) from exc
    return (str(respuesta["tag"]), Path(str(respuesta["pyz"])),
            Path(str(respuesta["sha"])))


def informa(tag: str, releases: str, pyz: Path, sha: Path) -> None:
    """Informe release/repo/assets, en un solo lugar (DIST-PUBLICAR-R2)."""
    print("release: %s" % tag)
    print("repo: %s" % releases)
    print("assets: %s %s" % (pyz.name, sha.name))


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="relay publicar", description=__doc__)
    ap.add_argument("--repo", default=None,
                    help="checkout a publicar (por defecto, el de este archivo)")
    ap.add_argument("--salida", default=None,
                    help="dir donde deja relay.pyz y el .sha256 "
                         "(por defecto, uno temporal)")
    ap.add_argument("--releases", default=RELEASES,
                    help="repo de releases (por defecto, %s)" % RELEASES)
    ap.add_argument("--gh", default="gh",
                    help="binario gh a usar (tests: un simulado)")
    ap.add_argument("--notas", default=None, help="notas del release")
    args = ap.parse_args(argv)
    base = _paths.SCRIPTS
    if args.repo:
        repo = Path(args.repo).resolve()
    elif base.is_file():
        print("relay publicar: corre desde el checkout, no desde relay.pyz",
              file=sys.stderr)
        return 1
    else:
        repo = base.parent
    if args.salida:
        salida = Path(args.salida).resolve()
        salida.mkdir(parents=True, exist_ok=True)
        try:
            tag, pyz, sha = publicar(repo, salida, gh=args.gh,
                                     releases=args.releases, notas=args.notas)
        except ValueError as exc:
            print("relay publicar: error: %s" % exc, file=sys.stderr)
            return 1
    else:
        with tempfile.TemporaryDirectory(prefix="relay-publicar-") as tmp:
            try:
                tag, pyz, sha = publicar(repo, Path(tmp), gh=args.gh,
                                         releases=args.releases,
                                         notas=args.notas)
            except ValueError as exc:
                print("relay publicar: error: %s" % exc, file=sys.stderr)
                return 1
            informa(tag, args.releases, pyz, sha)
            return 0
    informa(tag, args.releases, pyz, sha)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
