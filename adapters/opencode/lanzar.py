#!/usr/bin/env python3
"""Lo propio del harness de OpenCode para el núcleo del lanzador.

PLUGIN-NO-LANZA: el plugin ya no invoca este adapter; el tick lo corre el fondo
único (`scripts/barrido.py`) sobre el núcleo de `scripts/lanzar.py`. Aquí solo
quedan las lecturas de la base de OpenCode y la reconciliación de sus claims,
que se inyectan en el núcleo al cargarse. No hay aquí ninguna función de
política. El harness por defecto (`PROPIO`) vive en el núcleo desde CUPO-REAL
(una sola fuente, igual en todo proceso): este adapter ya no lo inyecta.

El `if __name__ == "__main__"` se conserva para invocaciones a mano y para el
candado TICK-MODULO-UNICO, no como entrada del plugin.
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
import inbox  # noqa: E402
from pid_vivo import pid_vivo  # noqa: E402

_NUCLEO = "lanzar_nucleo"
nucleo = sys.modules.get(_NUCLEO)
if nucleo is None:
    _spec = importlib.util.spec_from_file_location(_NUCLEO, os.path.join(_SCRIPTS, "lanzar.py"))
    nucleo = importlib.util.module_from_spec(_spec)
    sys.modules[_NUCLEO] = nucleo
    _spec.loader.exec_module(nucleo)


def _db_path(db_path: str | None = None) -> str:
    """La ruta la resuelve este harness: opción explícita, entorno o defecto."""
    return (db_path or os.environ.get("OPENCODE_DB")
            or os.path.expanduser("~/.local/share/opencode/opencode.db"))


_WAKE = None


def _db(ruta: str):
    """LECTURA-ACOTADA: reusa la única apertura del driver (ro + plazo de 60 s)."""
    global _WAKE
    if _WAKE is None:
        spec = importlib.util.spec_from_file_location("lanzar_opencode_wake",
                                                      os.path.join(_RAIZ, "wake.py"))
        _WAKE = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = _WAKE
        spec.loader.exec_module(_WAKE)
    return _WAKE._db(ruta)


def _is_session_failed(sid: str, db_path: str | None = None) -> str | None:
    """Si la última vuelta terminó failed, retorna el mensaje de error, si no None."""
    ruta = _db_path(db_path)
    if not os.path.exists(ruta):
        return None
    try:
        db = _db(ruta)
        row = db.execute(
            "select data from session_message where session_id = ? and type = 'idle' order by time_created desc limit 1",
            (sid,),
        ).fetchone()
        db.close()
        if not row:
            return None
        # TICK-PLAZO: el `data` de un mensaje idle puede crecer sin tope y es
        # lo que el sample dejaba en `_json.scanner_call` (46 min al 100 %).
        # El parser acotado del núcleo no mete blobs grandes en json.loads.
        data = nucleo._json_acotado(row[0])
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
    records = {e.get("id"): e for e in inbox.launch_records(root)}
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
            inbox.write_request(path, entry)
            nucleo._notify_launch_error(root, entry, "inicio incierto tras caída; reserva retenida, requiere reconciliación")


nucleo._is_session_failed = _is_session_failed
nucleo._fallback_session_id = _fallback_session_id
nucleo._reconcile_claims = _reconcile_claims
# `sys.modules["lanzar"]` ya no se inyecta aquí: el núcleo se registra a sí
# mismo en scripts/lanzar.py (TICK-MODULO-UNICO), así cualquier adapter puede
# cargarlo con otro nombre sin cumplir un supuesto del núcleo.

if __name__ == "__main__":
    sys.exit(nucleo.main(sys.argv[1:]))
else:
    # `import lanzar` desde esta ruta y desde scripts/ debe devolver el mismo
    # módulo de política (parches y tests existentes), ahora sin el plugin.
    sys.modules[__name__] = nucleo
