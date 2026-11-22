#!/usr/bin/env python3
"""Publica el binario como release en agent-relay-releases (DIST-PUBLICAR).

Solo stdlib. La publica solo el dueño (o `mergear`, si se automatiza):
dev, PM y PO no publican. Crea el release con `gh release create`
en el repo de releases: tag = versión del binario (short sha de
`build.prepara`), assets = relay.pyz + su .sha256.

Se niega si el árbol está sucio, si el commit no está en `origin/main`
o si el tag ya existe. No toca la red salvo el `gh` que invoca; los
tests usan un `gh` simulado y un repo temporal.
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build  # noqa: E402 -- exige python3 >= mínimo antes de publicar

RELEASES = "mcalza96/agent-relay-releases"


def corre(cmd: list[str], cwd: Path | None = None) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(cmd, capture_output=True, text=True,
                              timeout=120,
                              cwd=str(cwd) if cwd is not None else None)
    except FileNotFoundError:
        raise ValueError("no se encontró %s en el PATH" % cmd[0])


def esta_en_main(repo: Path, head: str) -> bool:
    """True si head es ancestro de origin/main (el commit ya está en main)."""
    r = corre(["git", "merge-base", "--is-ancestor", head, "origin/main"],
              cwd=repo)
    return r.returncode == 0


def tag_existe(gh: str, releases: str, tag: str) -> bool:
    """True si el tag ya tiene release (gh release view sale 0)."""
    r = corre([gh, "release", "view", tag, "--repo", releases])
    return r.returncode == 0


def rol_sesion(repo: Path) -> tuple[str | None, str | None]:
    """Resuelve la identidad vigente igual que el guard: worktree dev o buzón.

    Una sesión sin marca de relay es el dueño interactivo, que conserva permiso.
    """
    for checkout in {repo.resolve(), Path.cwd().resolve()}:
        try:
            pointer = (checkout / ".git").read_text(encoding="utf-8").strip()
            if pointer.startswith("gitdir: "):
                gitdir = (checkout / pointer[8:]).resolve()
                ficha = json.loads((gitdir / "scrum-dev.json").read_text(encoding="utf-8"))
                if ficha.get("directory") and Path(ficha["directory"]).resolve() == checkout:
                    return "dev", "worktree-dev"
        except (OSError, ValueError, json.JSONDecodeError):
            pass
    buzon = os.environ.get("AGENT_RELAY_BUZON", "").strip()
    if buzon == "PO":
        return "po", "AGENT_RELAY_BUZON"
    if buzon.startswith("PM-"):
        return "pm", "AGENT_RELAY_BUZON"
    return None, None


def exige_dueno(repo: Path) -> None:
    rol, detalle = rol_sesion(repo)
    if rol:
        raise ValueError("bloqueado: publicar-solo-dueno (%s, %s). "
                         "Solo el dueño publica releases en agent-relay-releases."
                         % (rol, detalle))


def publicar(repo: Path, salida: Path, gh: str = "gh",
             releases: str = RELEASES, notas: str | None = None,
             ) -> tuple[str, Path, Path]:
    """Construye y crea el release; devuelve (tag, pyz, sha).

    Lanza ValueError con el motivo del rechazo (árbol sucio, fuera de
    main, tag repetido, fallo de gh).
    """
    exige_dueno(repo)
    version, head = build.prepara(repo)
    if not esta_en_main(repo, head):
        raise ValueError("commit %s no está en origin/main: "
                         "mergea antes de publicar" % head)
    if tag_existe(gh, releases, version):
        raise ValueError("tag %s ya existe en %s: nada que publicar"
                         % (version, releases))
    pyz, sha, version2, _ = build.construye(repo, salida)
    assert version2 == version, (version2, version)
    cmd = [gh, "release", "create", version, str(pyz), str(sha),
           "--repo", releases, "--title", version,
           "--notes", notas or ("relay %s (commit %s)" % (version, head))]
    r = corre(cmd)
    if r.returncode != 0:
        raise ValueError("gh release create falló: %s" % r.stderr.strip())
    return version, pyz, sha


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
    base = Path(__file__).resolve().parent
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
