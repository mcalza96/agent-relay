#!/usr/bin/env python3
"""Lo propio del lanzador de OpenCode: tres lecturas de su base, por el puerto.

PLUGIN-NO-LANZA: el tick lo corre el fondo único sobre `scripts/lanzar.py`.
Antes este módulo parcheaba el núcleo, un segundo puerto por inyección. Ahora
solo expone lecturas privadas que el núcleo pide al puerto (`harness.py`), sin
asignar atributos en `scripts/`.
"""
from __future__ import annotations

import glob
import importlib.util
import json
import os
import sys

_RAIZ = os.path.dirname(os.path.abspath(__file__))
_SCRIPTS = os.path.normpath(os.path.join(_RAIZ, "../../scripts"))
sys.path.insert(0, _SCRIPTS)
import harness as puerto  # noqa: E402  (único módulo de scripts/ permitido)

_EXTRA = None
_WAKE = None


def _ctx() -> dict:
    global _EXTRA
    if _EXTRA is None:
        _EXTRA = puerto.contexto(None)["numeros"]["_extra"]
    return _EXTRA


def _wake():
    """El driver opencode (lectura de su base), por ruta; nunca el núcleo."""
    global _WAKE
    if _WAKE is None:
        spec = importlib.util.spec_from_file_location("lanzar_opencode_wake",
                                                      os.path.join(_RAIZ, "wake.py"))
        _WAKE = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = _WAKE
        spec.loader.exec_module(_WAKE)
    return _WAKE


def _db_path(db_path: str | None = None) -> str:
    """La ruta la resuelve este harness: opción explícita, entorno o defecto."""
    return (db_path or os.environ.get("OPENCODE_DB")
            or os.path.expanduser("~/.local/share/opencode/opencode.db"))


def _db(ruta: str):
    """LECTURA-ACOTADA: reusa la única apertura del driver (ro + plazo de 60 s)."""
    return _wake()._db(ruta)


def _is_session_failed(sid: str, db_path: str | None = None) -> str | None:
    """Si la última vuelta terminó failed, retorna el mensaje de error, si no None."""
    ruta = _db_path(db_path)
    if not os.path.exists(ruta):
        return None
    try:
        db = _db(ruta)
        row = db.execute(
            "select data from session_message where session_id = ? and type = 'idle'"
            " order by time_created desc limit 1", (sid,)).fetchone()
        db.close()
        if not row:
            return None
        # TICK-PLAZO: el `data` de un mensaje idle puede crecer sin tope.
        data = _ctx()["tick_plazo"]._json_acotado(row[0])
        if not isinstance(data, dict) or data.get("outcome") != "failed":
            return None
        err = data.get("error") or {}
        return (err.get("message") if isinstance(err, dict) else str(err)) or "unknown error"
    except Exception:
        return None


def _fallback_session_id(db_path: str | None, entry: dict) -> str | None:
    ruta = _db_path(db_path)
    if not entry.get("title") or not os.path.exists(ruta):
        return None
    db = _db(ruta)
    try:
        rows = db.execute("select id from session_v2 where title = ?", (entry["title"],)).fetchall()
        if len(rows) > 1:
            raise ValueError(f"más de una sesión para {entry['id']}; requiere revisión")
        return rows[0][0] if rows else None
    finally:
        db.close()


def _reconcile_claims(root: str, db_path: str | None = None) -> None:
    # Solo recuperar una sesión con la identidad exacta del pedido, nunca por ticket.
    buzon = _ctx()["inbox"]
    nucleo = _ctx()["lanzar"]
    pid_vivo = _ctx()["pid_vivo"]
    records = {e.get("id"): e for e in buzon.launch_records(root)}
    for path in glob.glob(os.path.join(nucleo.qdir_of(root), "*.json.claim")):
        with open(path, encoding="utf-8") as f:
            entry = json.load(f)
        entry["_path"] = path
        prior = records.get(entry.get("id"))
        sid = prior.get("session") if prior else _fallback_session_id(db_path, entry)
        if sid:
            nucleo._record_session_locked(root, entry, sid)
        elif (entry.get("launcher_pid") and entry.get("status") == "launching"
              and not pid_vivo(entry["launcher_pid"])):
            entry.update(status="uncertain", error="el lanzador terminó sin registrar sesión")
            buzon.write_request(path, entry)
            nucleo._notify_launch_error(
                root, entry, "inicio incierto tras caída; reserva retenida, requiere reconciliación")
