#!/usr/bin/env python3
"""Entrada del plugin y único código propio del lanzador en OpenCode.

La política (cola, tick, cupo, recibo, CLI con sesión propia y detach) vive en
`scripts/lanzar.py`. Aquí queda solo lo que este harness sabe hacer: leer su
base, reconciliar sus claims y decir su nombre. Al cargarse inyecta esas
observaciones en el núcleo y se sustituye por él en `sys.modules`, de modo que
`import lanzar` desde esta ruta o desde `scripts/` devuelva el mismo módulo.
"""
from __future__ import annotations

import glob
import importlib.util
import json
import os
import sqlite3
import sys

_RAIZ = os.path.dirname(os.path.abspath(__file__))
_SCRIPTS = os.path.normpath(os.path.join(_RAIZ, "../../scripts"))
sys.path.insert(0, _SCRIPTS)
import inbox  # noqa: E402

_NUCLEO = "lanzar_nucleo"
nucleo = sys.modules.get(_NUCLEO)
if nucleo is None:
    _spec = importlib.util.spec_from_file_location(_NUCLEO, os.path.join(_SCRIPTS, "lanzar.py"))
    nucleo = importlib.util.module_from_spec(_spec)
    sys.modules[_NUCLEO] = nucleo
    _spec.loader.exec_module(nucleo)

PROPIO = "opencode"
DB = os.environ.get("OPENCODE_DB", os.path.expanduser("~/.local/share/opencode/opencode.db"))


def _is_session_failed(sid: str, db_path: str = DB) -> str | None:
    """Si la última vuelta terminó failed, retorna el mensaje de error, si no None."""
    db_path = db_path or DB
    if not os.path.exists(db_path):
        return None
    try:
        db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        row = db.execute(
            "select data from session_message where session_id = ? and type = 'idle' order by time_created desc limit 1",
            (sid,),
        ).fetchone()
        db.close()
        if not row:
            return None
        data = json.loads(row[0])
        if not isinstance(data, dict) or data.get("outcome") != "failed":
            return None
        err = data.get("error") or {}
        return (err.get("message") if isinstance(err, dict) else str(err)) or "unknown error"
    except Exception:
        return None


def _fallback_session_id(db_path: str, entry: dict) -> str | None:
    db_path = db_path or DB
    if not entry.get("title") or not os.path.exists(db_path):
        return None
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        rows = db.execute("select id from session_v2 where title = ?", (entry["title"],)).fetchall()
        if len(rows) > 1:
            raise ValueError(f"más de una sesión para {entry['id']}; requiere revisión")
        return rows[0][0] if rows else None
    finally:
        db.close()


def _reconcile_claims(root: str, db_path: str) -> None:
    # Solo recuperar una sesión con la identidad exacta del pedido, nunca por ticket.
    records = {e.get("id"): e for e in inbox.launch_records(root)}
    for path in glob.glob(os.path.join(nucleo.qdir_of(root), "*.json.claim")):
        with open(path, encoding="utf-8") as f:
            entry = json.load(f)
        entry["_path"] = path
        prior = records.get(entry.get("id"))
        sid = prior.get("session") if prior else _fallback_session_id(db_path, entry)
        if sid:
            nucleo._record_session_locked(root, entry, sid)
        elif entry.get("launcher_pid") and entry.get("status") == "launching":
            try:
                os.kill(entry["launcher_pid"], 0)
            except ProcessLookupError:
                entry.update(status="uncertain", error="el lanzador terminó sin registrar sesión")
                inbox.write_request(path, entry)
                nucleo._notify_launch_error(root, entry, "inicio incierto tras caída; reserva retenida, requiere reconciliación")
            except PermissionError:
                pass  # No demostrar la muerte del proceso no permite liberar su reserva.


nucleo.PROPIO = PROPIO
nucleo.DB = DB
nucleo._is_session_failed = _is_session_failed
nucleo._fallback_session_id = _fallback_session_id
nucleo._reconcile_claims = _reconcile_claims

if __name__ == "__main__":
    sys.exit(nucleo.main(sys.argv[1:]))
else:
    sys.modules[__name__] = nucleo
