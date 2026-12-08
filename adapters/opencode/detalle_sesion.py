"""Traducción de la base de opencode a detalle de sesión (DEV-TOKENS).

Movimiento puro desde `adapters/opencode/harness.py` (R5): los ayudantes
`_entero`, `_bytes_estado`, `_detalle_tool`, `_fila_sesion`, `_mensajes`,
`_herramienta_parte`, `_turno_base`, `_detalle_nuevo`, `_detalle_viejo` y
`_totales_fila` vivían en `harness.py` y se movieron acá sin cambios; allá
queda solo el método del puerto, que importa/delega. Solo traduce la base
a forma neutral; la agregación queda en `scripts/observa_devs.py`.
"""

from __future__ import annotations

import gzip
import json
import sqlite3


def _entero(valor):
    """int sin bool, o None (los tokens ausentes no son cero)."""
    return valor if isinstance(valor, int) and not isinstance(valor, bool) else None


def _contexto(tok) -> int | None:
    """Único punto de contexto: `total` si la versión lo da, si no la suma v2."""
    if not isinstance(tok, dict):
        return None
    total = _entero(tok.get("total"))
    if total is not None:
        return total
    cache = tok.get("cache")
    if not isinstance(cache, dict):
        return None
    partes = (_entero(tok.get("input")), _entero(cache.get("read")),
              _entero(cache.get("write")))
    return sum(partes) if all(p is not None for p in partes) else None


def _contexto_db(db, sid: str) -> int | None:
    """Tokens del último mensaje assistant; una consulta acotada, sin recorrer la sesión."""
    try:
        filas = db.execute("select data from message where session_id = ?"
                           " and json_extract(data, '$.role') = 'assistant'"
                           " order by time_created desc limit 1", (sid,)).fetchall()
    except sqlite3.OperationalError:
        return None
    finally:
        try: db.close()
        except Exception: pass
    for (data,) in filas:
        try:
            d = json.loads(data)
        except (ValueError, TypeError):
            return None
        return _contexto(d.get("tokens")) if isinstance(d, dict) else None
    return None


# LIKE prefilter for mailbox reads: the same four spellings the sweep
# already uses (`_read_rows`, `_find_all_sessions`). Broad on purpose:
# SQL filters, the caller applies its exact read pattern on the few
# surviving rows.
_LECTURA_LIKES = ("%inbox.py read %", "%relay.py inbox read %",
                  "%relay.pyz inbox read %", "%relay inbox read %")


def _contexto_reclamo(db, sid: str) -> dict | None:
    """Bounded read-claim context for one session, or None.

    Raw rows only, oldest first: the caller parses them with its own
    patterns. Only PK lookups plus LIKE-prefiltered single-session scans
    run here, so rows that are not mailbox reads or sends never leave the
    base no matter how long the transcript grows. Unknown session or no
    observable transcript: None (the caller falls back to the full turno).
    """
    try:
        if db.execute("select 1 from session_v2 where id = ?",
                      (sid,)).fetchone() is None:
            return None
        directorio = db.execute("select directory from session_v2 where id = ?",
                                (sid,)).fetchone()
        primera = db.execute("select data from session_message where session_id = ?"
                             " and type = 'user' order by time_created limit 1",
                             (sid,)).fetchone()
        ultima = db.execute("select data from session_message where session_id = ?"
                            " and type = 'user' order by time_created desc limit 1",
                            (sid,)).fetchone()
        firmantes = db.execute("select data from session_message where session_id = ?"
                               " and type = 'assistant' and data like '%--from%'",
                               (sid,)).fetchall()
        likes = " or ".join("data like ?" for _ in _LECTURA_LIKES)
        lecturas = db.execute("select data from session_message where session_id = ?"
                              " and type = 'assistant' and (" + likes + ")"
                              " order by time_created",
                              (sid, *_LECTURA_LIKES)).fetchall()
    except sqlite3.OperationalError:
        return None
    return {"directorio": directorio[0] if directorio else "",
            "primera": primera, "ultima": ultima,
            "firmantes": firmantes, "lecturas": lecturas}


def _bytes_estado(state: dict) -> int:
    """Bytes de la salida de una tool (lo que el modelo vuelve a leer).

    Tablas nuevas: `output` (str). Espejo viejo: `content` ([{text}]).
    Nunca trae ambas con el mismo texto, así que se suman.
    """
    total = 0
    salida = state.get("output")
    if isinstance(salida, str):
        total += len(salida.encode("utf-8"))
    contenido = state.get("content")
    if isinstance(contenido, list):
        for c in contenido:
            if isinstance(c, dict) and isinstance(c.get("text"), str):
                total += len(c["text"].encode("utf-8"))
    return total


def _detalle_tool(tool: str, entrada) -> dict:
    """Lo mínimo para clasificar sin releer.

    `read` trae archivo y si va sin rango (una sola clave: `filePath`
    en las nuevas, `path` en el espejo viejo); `bash` trae el comando
    recortado (igual en ambas).
    """
    if tool == "read" and isinstance(entrada, dict):
        archivo = entrada.get("filePath", entrada.get("path"))
        return {"archivo": archivo,
                "sin_rango": set(entrada) in ({"filePath"}, {"path"})}
    if tool in ("bash", "shell") and isinstance(entrada, dict):
        cmd = entrada.get("command")
        return {"comando": str(cmd)[:200] if cmd else ""}
    return {}


def _fila_sesion(db, tabla: str, sid: str):
    """Fila dict de `session`/`session_v2`, o None (tabla ausente = None)."""
    try:
        row = db.execute(f"select * from {tabla} where id = ?", (sid,)).fetchone()
    except sqlite3.OperationalError:
        return None
    if row is None:
        return None
    return {d[0]: v for d, v in zip(db.execute(
        f"select * from {tabla} limit 0").description, row)}


def _mensajes(db, tabla: str, sid: str) -> list:
    """(id, creado, actualizado, data) ordenados, o [] sin tabla."""
    try:
        return db.execute(
            f"select id, time_created, time_updated, data from {tabla}"
            " where session_id = ? order by time_created, id",
            (sid,)).fetchall()
    except sqlite3.OperationalError:
        return []


def _herramienta_parte(parte: dict) -> dict:
    """Evento tool canónico desde una parte nueva o vieja."""
    state = parte.get("state") if isinstance(parte.get("state"), dict) else {}
    nombre = parte.get("tool") or parte.get("name") or ""
    return {"herramienta": nombre, "bytes": _bytes_estado(state),
            "detalle": _detalle_tool(nombre, state.get("input"))}


def _turno_base(k: int, creado, actualizado) -> dict:
    return {"k": k, "inicio_ms": creado, "fin_ms": actualizado,
            "contexto": None, "entrada": None, "cache": None,
            "salida": None, "razonamiento": None, "herramientas": []}


def _detalle_nuevo(db, sid: str, fila, mensajes: list) -> dict:
    """Turnos con tokens por mensaje (tablas nuevas) + totales de la fila."""
    try:
        partes = db.execute("select message_id, data from part"
                            " where session_id = ?", (sid,)).fetchall()
    except sqlite3.OperationalError:
        partes = []
    por_mensaje: dict[str, list] = {}
    for mid, data in partes:
        try:
            d = json.loads(data)
        except (ValueError, TypeError):
            continue
        if isinstance(d, dict) and d.get("type") == "tool":
            por_mensaje.setdefault(mid, []).append(d)
    turnos = []
    for mid, creado, actualizado, data in mensajes:
        try:
            d = json.loads(data)
        except (ValueError, TypeError):
            continue
        if not isinstance(d, dict) or d.get("role") != "assistant":
            continue
        t = _turno_base(len(turnos) + 1, creado, actualizado)
        tok = d.get("tokens") or {}
        cache = tok.get("cache") or {}
        t.update(contexto=_contexto(tok),
                 entrada=_entero(tok.get("input")),
                 cache=_entero(cache.get("read")),
                 salida=_entero(tok.get("output")),
                 razonamiento=_entero(tok.get("reasoning")),
                 herramientas=[_herramienta_parte(p)
                               for p in por_mensaje.get(mid, [])])
        turnos.append(t)
    compactaciones = 0
    for _, _, _, data in mensajes:
        try:
            d = json.loads(data)
        except (ValueError, TypeError):
            continue
        if not isinstance(d, dict) or d.get("role") != "user":
            continue
        s = d.get("summary") or {}
        if isinstance(s, dict) and s.get("title"):
            compactaciones += 1
    return {"turnos": turnos, "compactaciones": compactaciones,
            "totales": _totales_fila(fila)}


def _detalle_viejo(db, sid: str, fila) -> dict:
    """Espejo viejo: turnos y herramientas sin tokens por turno (None).

    Los bytes sí están (salida de cada parte) y los totales en la fila de
    `session_v2`; las compactaciones son filas `compaction`.
    """
    turnos = []
    try:
        filas = db.execute(
            "select time_created, time_updated, data from session_message"
            " where session_id = ? and type = 'assistant'"
            " order by time_created, id", (sid,)).fetchall()
    except sqlite3.OperationalError:
        filas = []
    for creado, actualizado, data in filas:
        try:
            datos = json.loads(data)
        except (ValueError, TypeError):
            continue
        if not isinstance(datos, dict):
            continue
        contenido = datos.get("content")
        if not isinstance(contenido, list):
            continue
        t = _turno_base(len(turnos) + 1, creado, actualizado)
        t["herramientas"] = [
            _herramienta_parte(p) for p in contenido
            if isinstance(p, dict) and p.get("type") == "tool"]
        turnos.append(t)
    try:
        compactaciones = db.execute(
            "select count(*) from session_message where session_id = ?"
            " and type = 'compaction'", (sid,)).fetchone()[0]
    except sqlite3.OperationalError:
        compactaciones = 0
    return {"turnos": turnos, "compactaciones": compactaciones,
            "totales": _totales_fila(fila)}


def _totales_fila(fila) -> dict | None:
    """Tokens del pedido desde la fila de la sesión, o None sin fila."""
    if not isinstance(fila, dict):
        return None
    return {"entrada": _entero(fila.get("tokens_input")),
            "cache": _entero(fila.get("tokens_cache_read")),
            "salida": _entero(fila.get("tokens_output")),
            "razonamiento": _entero(fila.get("tokens_reasoning"))}


def _detalle(db, sid: str) -> dict:
    """Turnos, contexto, tokens y herramientas de la sesión (solo lectura).

    Los devs lanzados por `run` escriben el espejo viejo (`session_v2` /
    `session_message`); las sesiones interactivas, las tablas nuevas
    (`session` / `message` / `part`). Se lee la que tenga mensajes del
    turno para este sid: cada mensaje `assistant` es un turno y cada
    parte `tool` trae herramienta, entrada y salida (los bytes salen de
    la salida, nunca del modelo). Los tokens del pedido salen de la fila
    de la sesión; el contexto por turno solo existe en las tablas nuevas
    (el espejo viejo no lo anota: esos turnos traen None, sin inventar).
    `compactaciones` = resúmenes titulados (nuevas) o filas `compaction`
    (viejas). Sesión ausente en ambas: KeyError (el que llama informa
    «sin datos»).
    """
    nueva = _fila_sesion(db, "session", sid)
    vieja = _fila_sesion(db, "session_v2", sid)
    if nueva is None and vieja is None:
        raise KeyError(f"sesion no observada por el puerto: {sid!r}")
    mensajes = _mensajes(db, "message", sid)
    if mensajes:
        return _detalle_nuevo(db, sid, nueva, mensajes)
    return _detalle_viejo(db, sid, vieja)


def _datos_archivo(db, sid: str, traducir) -> dict:
    """Filas crudas → dato neutral; `traducir` lo da el núcleo (sin DB aquí)."""
    cols_s = [c[1] for c in db.execute("pragma table_info(session_v2)")]
    cols_m = [c[1] for c in db.execute("pragma table_info(session_message)")] \
        if any(r[0] == "session_message" for r in
               db.execute("select name from sqlite_master where type='table'")) else []
    # Solo la sesión, sus hijas (recursivo) y su padre: nunca la base entera
    # (3,9 GB en producción; leerla por sesión dejó el reap en minutos y GB).
    ids = [r[0] for r in db.execute(
        "with recursive h(id) as (select ? union select s.id from session_v2 s"
        " join h on s.parent_id = h.id) select id from h", (sid,))]
    padre = db.execute("select parent_id from session_v2 where id = ?", (sid,)).fetchone()
    if padre and padre[0]:
        ids.append(padre[0])
    marcas = ",".join("?" * len(ids))
    sesiones = [dict(zip(cols_s, r)) for r in db.execute(
        f"select * from session_v2 where id in ({marcas})", ids)]
    mensajes = [dict(zip(cols_m, r)) for r in db.execute(
        f"select * from session_message where session_id in ({marcas}) order by rowid",
        ids)] if cols_m else []
    return traducir(sesiones, mensajes, sid)


def _db_archivada(ruta: str):
    """DB en memoria con las filas del archivo `.jsonl.gz` de una sesión liberada.

    `liberar` archiva la sesión y la borra de la base viva; el archivo guarda las
    filas del espejo viejo, así que `detalle` la lee igual que antes de borrarla.
    """
    db = sqlite3.connect(":memory:")
    db.execute("create table session_v2 (id, parent_id, tokens_input, tokens_output,"
               " tokens_reasoning, tokens_cache_read)")
    db.execute("create table session_message (id integer primary key, session_id, type,"
               " time_created, time_updated, data)")
    with gzip.open(ruta, "rt", encoding="utf-8") as f:
        for linea in f:
            reg = json.loads(linea)
            fila = reg.get("fila") or {}
            if reg.get("tabla") == "sesion":
                db.execute("insert into session_v2 values (?,?,?,?,?,?)", tuple(fila.get(k) for k in (
                    "id", "parent_id", "tokens_input", "tokens_output", "tokens_reasoning", "tokens_cache_read")))
            elif reg.get("tabla") == "session_message":
                data = fila.get("data") if isinstance(fila.get("data"), dict) else {}
                t = data.get("time") if isinstance(data.get("time"), dict) else {}
                db.execute("insert into session_message (session_id, type, time_created, time_updated, data)"
                           " values (?,?,?,?,?)", (fila.get("session_id"), fila.get("type"), t.get("created"),
                                                   t.get("completed") or t.get("created"), json.dumps(fila.get("data"))))
    return db
