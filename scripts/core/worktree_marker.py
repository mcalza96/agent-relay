"""Ficha de identidad de un worktree de dev (capa 0).

`metadata` y su lectura del gitdir bajaron de `worktree.state`: `core.config`
los necesita para resolver la gestión sin importar una capa superior.
`worktree.state` reexporta los mismos objetos, sin copia.
"""
from __future__ import annotations

import json
from pathlib import Path

from core.paths import DEV_MARKER

MARKER = DEV_MARKER


def gitdir(path: str) -> Path | None:
    """El gitdir de un worktree, o None si `path` no apunta a uno."""
    dot = Path(path) / ".git"
    if not dot.is_file():
        return None
    text = dot.read_text().strip()
    if not text.startswith("gitdir: "):
        return None
    return (Path(path) / text[8:]).resolve()


# Nombre con el que lo consumía `worktree.state` (y sus llamadores).
_gitdir = gitdir


def metadata(path: str) -> dict | None:
    """Solo worktrees creados por este ciclo; no consulta Git ni infiere la app del buzón."""
    gd = gitdir(path)
    marker = gd / MARKER if gd else None
    if marker is None or not marker.is_file():
        return None
    data = json.loads(marker.read_text())
    if not isinstance(data, dict) or data.get("directory") != str(Path(path).resolve()):
        raise ValueError("metadata de worktree inconsistente")
    return data
