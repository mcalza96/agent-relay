"""Puerto del harness opencode para lanzar devs (LANZAR-PUERTO, paso 4).

Declara solo LANZAR (INTEGRAR-PUERTO: ademas implementa `estado` sin declarar BASICA, que
exige tambien sesiones/encontrar/enviar; `estado` no llama `exigir`: lo consulta el nucleo
y un adapter sin el lanza NoSoportado). Sesion desconocida: KeyError, como el falso. La
vigilancia y el reap de opencode siguen en wake.py. El
proceso, el recibo y la suelta del turno los pone la política con las claves
`ejecutar` y `al_observar` del pedido (ver `harness.lanzar_proceso`).
"""
from __future__ import annotations

from contextlib import closing
import datetime
import json
import os
import shutil
import sqlite3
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

    def estado(self, sid: str) -> dict:
        """ocupada/inactiva desde `session_v2` (la DB de OPENCODE_DB); nunca informa `muerta`."""
        ruta = os.environ.get("OPENCODE_DB", os.path.expanduser("~/.local/share/opencode/opencode.db"))
        try:
            with closing(sqlite3.connect(f"file:{os.path.abspath(ruta)}?mode=ro", uri=True)) as db:
                fila = db.execute("select time_busy,time_idle from session_v2 where id=?", (sid,)).fetchone()
        except sqlite3.Error as exc:
            raise RuntimeError(f"runtime no observable: {exc}") from exc
        if fila is None:
            raise KeyError(f"sesion desconocida {sid!r}")
        libre = bool(fila[1]) and (fila[0] or 0) < fila[1]
        return {"estado": "inactiva" if libre else "ocupada",
                "desde": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")}
