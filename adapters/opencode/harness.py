"""Puerto del harness opencode para lanzar devs (LANZAR-PUERTO, paso 4).

Declara solo LANZAR: la vigilancia y el reap de opencode siguen en wake.py. El
proceso, el recibo y la suelta del turno los pone la política con las claves
`ejecutar` y `al_observar` del pedido (ver `harness.lanzar_proceso`).
"""
from __future__ import annotations

import json
import os
import shutil
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402

CAPACIDADES = frozenset({puerto.LANZAR})


def crear(root: str, capacidades=None):
    return Opencode(root, capacidades)


def _session_id(linea: str) -> str | None:
    try:
        evento = json.loads(linea)
        sid = evento.get("sessionID") if isinstance(evento, dict) else None
        return sid if isinstance(sid, str) and sid.startswith("ses_") else None
    except ValueError:
        return None


class Opencode(puerto.Harness):
    CAPACIDADES = CAPACIDADES

    def lanzar(self, pedido: dict) -> str:
        puerto.exigir(self._capacidades, puerto.LANZAR, "lanzar")
        binario = (pedido.get("binario") or shutil.which("opencode")
                   or os.path.expanduser("~/.opencode/bin/opencode"))
        cmd = [binario, "run", "--title", pedido["titulo"], "--format", "json"]
        return puerto.lanzar_proceso(pedido, cmd, _session_id)
