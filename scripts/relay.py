#!/usr/bin/env python3
"""Entrada `relay`: usa el binario si existe, si no sigue en Python (RUST-00)."""
import os
import sys
from pathlib import Path


def _binario():
    """El `relay` compilado, o None si hay que seguir en Python."""
    if os.environ.get("RELAY_DESDE_RUST"):
        return None
    repo = Path(__file__).resolve().parent.parent
    skill = os.environ.get("SCRUM_SKILL", "").strip()
    base_skill = (Path(skill).expanduser() if skill
                  else Path.home() / ".agents" / "skills" / "scrum-kanban-agents")
    for candidato in (repo / "target" / "release" / "relay",
                      base_skill / "bin" / "relay"):
        try:
            if candidato.is_file() and os.access(candidato, os.X_OK):
                return candidato
        except OSError:
            continue
    return None


if __name__ == "__main__":
    _destino = _binario()
    if _destino is not None:
        os.execv(str(_destino), [str(_destino), *sys.argv[1:]])
from core.bridge import alias; alias(__name__)
