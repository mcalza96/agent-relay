#!/usr/bin/env python3
"""Actualiza el binario relay.pyz desde agent-relay-releases (DIST-UPDATE).

Puente RUST-92-DIST: la actualización vive en el binario `relay`
(`relay dist update`, crate `relay-dist`, op `dist.update`); este módulo
conserva el CLI y los nombres que sus llamadores usan (`actualizar`,
`restaura`, `resuelve_destino`).

`relay update` descarga con `gh release download` desde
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
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # RELAY-PY-PATH: scripts/ antes que core, no por PYTHONPATH
from core import paths as _paths  # noqa: E402 -- rutas del paquete movido
from core import rust_puente  # noqa: E402 -- la actualización vive en el binario

import cli.relay as relay  # noqa: E402 -- exige python3 >= mínimo antes de actualizar

RELEASES = "mcalza96/agent-relay-releases"
TOKEN_ENV = "AGENT_RELAY_RELEASES_TOKEN"
API = "https://api.github.com"


def _llama(carga: dict) -> dict:
    """Respuesta del binario; el fallo del puente es ValueError, como antes."""
    try:
        return rust_puente.llamar("dist update", {"op": "dist.update", **carga})
    except RuntimeError as exc:
        raise ValueError(str(exc)) from exc


def actualizar(destino: Path, gh: str = "gh", releases: str = RELEASES,
               token: str | None = None) -> str:
    """Descarga, verifica e instala; devuelve el tag. Sin red en rollback."""
    respuesta = _llama({"destino": str(destino), "gh": gh,
                        "releases": releases, **({"token": token} if token else {})})
    return str(respuesta["tag"])


def restaura(destino: Path) -> None:
    """Vuelve al `.anterior` guardado, sin tocar la red."""
    _llama({"destino": str(destino), "rollback": True})


def destino_implicito() -> Path | None:
    """El .pyz que contiene a este relay, o None desde el checkout."""
    pyz = relay._pyz()
    return pyz if pyz is not None else None


def resuelve_destino(explicito: str | None) -> Path:
    if explicito:
        return Path(explicito).resolve()
    implicito = destino_implicito()
    if implicito is None:
        raise ValueError("corre desde el checkout, no desde relay.pyz: "
                         "pasa --destino RUTA con el relay.pyz instalado")
    return implicito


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
    except ValueError as exc:
        print("relay update: error: %s" % exc, file=sys.stderr)
        return 1
    print("update: %s ahora es %s" % (destino, tag))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
