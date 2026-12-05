"""Identity card of a dev worktree (layer 0).

RUST-51 bridge: the file reads stay here (effects), the decisions live in
`relay motor` (`worktree.*` ops). Same objects, same API.
"""
from __future__ import annotations

import json
from pathlib import Path

from core import rust_puente as _puente
from core.paths import DEV_MARKER

MARKER = DEV_MARKER


def gitdir(path: str) -> Path | None:
    """The gitdir of a worktree, or None if `path` points at none."""
    dot = Path(path) / ".git"
    if not dot.is_file():
        return None
    sufijo = _puente.llamar(
        "motor", {"op": "worktree.gitdir_de", "texto": dot.read_text().strip()},
    )["sufijo"]
    if sufijo is None:
        return None
    return (Path(path) / sufijo).resolve()


# Name its `worktree.state` consumers (and their callers) use.
_gitdir = gitdir


def metadata(path: str) -> dict | None:
    """Only worktrees created by this cycle; no git query, no app inference."""
    gd = gitdir(path)
    marker = gd / MARKER if gd else None
    if marker is None or not marker.is_file():
        return None
    datos = json.loads(marker.read_text())
    res = _puente.llamar(
        "motor", {"op": "worktree.validar", "datos": datos,
                  "directory": str(Path(path).resolve())},
    )
    if not res["valida"]:
        raise ValueError(res["error"])
    return datos
