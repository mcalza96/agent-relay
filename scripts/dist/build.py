#!/usr/bin/env python3
"""Construye `relay.pyz` (zipapp) y su sha256 desde el commit exacto (DIST-BIN).

Puente RUST-92-DIST: el empaquetado vive en el binario `relay`
(`relay dist build`, crate `relay-dist`, ops `dist.build` y
`dist.manifiesto`); este módulo conserva el CLI y los nombres que sus
llamadores usan (`construye`, `prepara`, `MAIN_SHIM`).

Solo stdlib más el puente. La versión sale del commit (`git rev-parse`),
no de un número a mano; con el árbol sucio se niega (el binario debe
describir exactamente un commit).
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # RELAY-PY-PATH: scripts/ antes que core
from core import paths as _paths  # noqa: E402 -- raíz del checkout movido
from core import rust_puente  # noqa: E402 -- el empaquetado vive en el binario

MAIN_SHIM = ('import sys as _sys\n'
             'import relay as _relay\n'
             'if __name__ == "__main__":\n'
             '    _sys.exit(_relay.main())\n')

INTERPRETE = "/usr/bin/env python3"


def _llama(op: str, carga: dict) -> dict:
    """Respuesta del binario; el fallo del puente es ValueError, como antes."""
    try:
        return rust_puente.llamar("dist build", {"op": op, **carga})
    except RuntimeError as exc:
        raise ValueError(str(exc)) from exc


def _respaldo() -> str:
    """Checkout que corre el puente: de él salen los `adapters/` cuando el
    repo a empaquetar no trae (paridad con `vuelca_commit`)."""
    return str(_paths.REPO)


def prepara(repo: Path) -> tuple[str, str]:
    """(versión corta, sha completo) del commit exacto; falla si está sucio."""
    respuesta = _llama("dist.manifiesto",
                       {"repo": str(repo), "respaldo": _respaldo()})
    return (str(respuesta["version"]), str(respuesta["head"]))


def construye(repo: Path, salida: Path) -> tuple[Path, Path, str, str]:
    """Arma relay.pyz + sha256 en salida; devuelve (pyz, sha, versión, head)."""
    respuesta = _llama("dist.build", {"repo": str(repo), "salida": str(salida),
                                      "respaldo": _respaldo()})
    return (Path(str(respuesta["pyz"])), Path(str(respuesta["sha"])),
            str(respuesta["version"]), str(respuesta["head"]))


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
