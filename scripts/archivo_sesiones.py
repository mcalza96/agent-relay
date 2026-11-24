#!/usr/bin/env python3
"""Archivo de sesiones opencode antes del borrado (épica DREAM, F1).

`archivar(db, raiz_gestion, sid)` escribe `.sesiones/AAAA-MM/<sid>.jsonl.gz` con la
sesión pedida más todas sus hijas (recursivo por `session_v2.parent_id`; `opencode
session delete` borra en cascada, así que lo que no se archive aquí se pierde) y
agrega 1 fila a `.sesiones/metricas.jsonl`.

Si algo falla, lanza la excepción: quien llama NO borra (nunca se pierde una
sesión sin archivo). El enganche vive en `_borrar_sesion`
(`adapters/opencode/wake.py`): archiva primero y solo borra si archivar no lanzó.

Esquema de fila v1 (nombres OTel GenAI donde existen):

- `gen_ai.conversation.id`, `titulo`, `rol` (dev|pm|po), `ticket`, `buzon`,
  `proyecto`, `gen_ai.request.model`, `inicio` (ISO), `duracion_s`,
- `gen_ai.usage.input_tokens`, `gen_ai.usage.output_tokens`,
  `gen_ai.usage.reasoning.output_tokens`, `gen_ai.usage.cache_read.input_tokens`,
- `espera_primer_token_s` (Σ time.firstToken − time.created de los mensajes
  assistant, ~ gen_ai.response.time_to_first_chunk),
- `gen_ai.conversation.compacted` (conteo de filas type='compaction'),
- `gen_ai.invoke_agent.tool_calls`, `herramientas` ({nombre: {n, s}}),
- `shell_exit_no_cero` (tool parts shell/bash con state.metadata.exit != 0),
- `bloqueo_primera_vez` (1 si el guard bloqueó exactamente una vez: funcionó
  a la primera, no es fricción; el paquete lo suma como tasa),
- `firmas` (F2: `scripts/firmas.py` sobre los eventos archivados; re-calculable
  desde el .gz), `archivo` (ruta del .gz),
- `esquema: 1`, `relay_version` (de `SKILL.md` `version:`).

El razonamiento cifrado no se archiva (D-4: no es legible y no comprime): se
quita toda clave `reasoningEncryptedContent` del .gz (los conteos de
`gen_ai.usage.reasoning.output_tokens` igual vienen de `tokens.reasoning`).

Los tokens se suman de los mensajes (`tokens.input/output/reasoning`,
`tokens.cache.read`); si los mensajes no traen tokens se usan las columnas
`tokens_*` de `session_v2` cuando existen (la base mínima de los tests no las
tiene). `metricas(db, sid, raiz_gestion=None)`: sin `raiz_gestion` el buzón de un
dev se resuelve por la sesión padre; con `raiz_gestion` se consulta además
`<raiz>/inbox/.lanzar/log` (sesión → PM que la lanzó).
"""
from __future__ import annotations

import datetime
import gzip
import json
import os
import re
import sqlite3

import firmas
import roles

DIR = ".sesiones"
ESQUEMA = 1

_TO_DEV = re.compile(r"TO:\s*dev\s+([\w-]+)", re.IGNORECASE)
_TITLE_DEV = re.compile(r"dev\s+([\w-]+)", re.IGNORECASE)
_VERSION = re.compile(r"^\s*version:\s*(\S+)", re.MULTILINE)


def _tablas(db: sqlite3.Connection) -> set[str]:
    return {r[0] for r in db.execute("select name from sqlite_master where type='table'")}


def _columnas(db: sqlite3.Connection, tabla: str) -> list[str]:
    return [c[1] for c in db.execute(f"pragma table_info({tabla})")]


def _hijas(db: sqlite3.Connection, sid: str) -> list[str]:
    return [r[0] for r in db.execute(
        "with recursive h(id) as (select id from session_v2 where parent_id=? "
        "union all select s.id from session_v2 s join h on s.parent_id=h.id) "
        "select id from h", (sid,))]


def _fila_sesion(db: sqlite3.Connection, sid: str) -> dict:
    cols = _columnas(db, "session_v2")
    row = db.execute("select * from session_v2 where id=?", (sid,)).fetchone()
    if row is None:
        raise ValueError(f"sesión desconocida: {sid}")
    return dict(zip(cols, row))


def _mensajes(db: sqlite3.Connection, sid: str) -> tuple[list, list]:
    cols = _columnas(db, "session_message")
    orden = "seq" if "seq" in cols else "rowid"
    return db.execute(
        f"select * from session_message where session_id=? order by {orden}", (sid,)).fetchall(), cols


def _quitar_cifrado(obj):
    """Saca el razonamiento cifrado (D-4): no es legible y no comprime."""
    if isinstance(obj, dict):
        return {k: _quitar_cifrado(v) for k, v in obj.items() if k != "reasoningEncryptedContent"}
    if isinstance(obj, list):
        return [_quitar_cifrado(v) for v in obj]
    return obj


def _texto_usuario(data: str) -> str:
    try:
        datos = json.loads(data)
    except ValueError:
        return data
    if not isinstance(datos, dict):
        return ""
    partes = datos.get("content") if isinstance(datos.get("content"), list) else []
    return datos.get("text") or "".join(c.get("text", "") for c in partes if isinstance(c, dict))


def _primer_usuario(db: sqlite3.Connection, sid: str) -> str:
    try:
        row = db.execute("select data from session_message where session_id=? and type='user'"
                         " order by time_created limit 1", (sid,)).fetchone()
    except sqlite3.OperationalError:
        return ""
    return _texto_usuario(row[0]) if row else ""


def _destinatario(db: sqlite3.Connection, sid: str) -> str | None:
    texto = _primer_usuario(db, sid)
    m = re.match(r"[\s\"'`]*TO:\s*([\w-]+(?:\.[\w-]+)*)", texto) or \
        re.match(r"[\s\"'`]*[Ee]res\s+(?:(?:el|la)\s+)?((?:PM|Director)-[\w.-]+|PO)(?![\w-]|\.[\w-])", texto)
    return m.group(1) if m else None


def _firmantes(db: sqlite3.Connection, sid: str) -> set[str]:
    firma = re.compile(r"inbox\.py\s+send\b[^\n;&|]*?--from[=\s]+[\"']?([\w.-]+)")
    try:
        filas = db.execute("select data from session_message where session_id=? and type='assistant'"
                           " and data like '%--from%'", (sid,))
    except sqlite3.OperationalError:
        return set()
    out: set[str] = set()
    for (datos,) in filas:
        try:
            contenido = json.loads(datos).get("content") or []
        except (ValueError, AttributeError):
            continue
        for c in contenido if isinstance(contenido, list) else []:
            cmd = ((c.get("state") or {}).get("input") or {}).get("command") \
                if isinstance(c, dict) else None
            if isinstance(cmd, str):
                out.update(firma.findall(cmd))
    return out


def _ticket(db: sqlite3.Connection, sid: str, titulo: str | None) -> str | None:
    m = _TITLE_DEV.search(titulo or "")
    if m:
        return m.group(1)
    m = _TO_DEV.search(_primer_usuario(db, sid))
    return m.group(1) if m else None


def _rol(db: sqlite3.Connection, sid: str, titulo: str | None, parent_id) -> str:
    if parent_id is not None:
        return "dev"
    if titulo and titulo.strip().lower().startswith("dev"):
        return "dev"
    if _ticket(db, sid, titulo):
        return "dev"
    dest = _destinatario(db, sid)
    if dest == roles.po() or (titulo or "").strip() == roles.po():
        return "po"
    if dest and (dest.startswith("PM-") or dest.startswith("Director-")):
        return "pm"
    if dest == "dev":
        return "dev"
    firmas = _firmantes(db, sid)
    if roles.po() in firmas:
        return "po"
    if any(f.startswith("PM-") for f in firmas):
        return "pm"
    return "pm"


def _buzon(db: sqlite3.Connection, sid: str, rol: str, raiz_gestion: str | None) -> str | None:
    dest = _destinatario(db, sid)
    firmas = _firmantes(db, sid)
    pms = sorted(f for f in firmas if f.startswith("PM-"))

    def pm_o_po(nombre: str | None) -> str | None:
        if nombre == roles.po() or (nombre and nombre.startswith("PM-")):
            return nombre
        return None

    if rol in ("pm", "po"):
        return pm_o_po(dest) or (pms[0] if pms else (roles.po() if roles.po() in firmas else None))
    # dev: 1) lanzar/log, 2) padre, 3) firmantes
    if raiz_gestion:
        try:
            with open(os.path.join(raiz_gestion, "inbox", ".lanzar", "log"), encoding="utf-8") as f:
                for line in f:
                    try:
                        e = json.loads(line)
                    except ValueError:
                        continue
                    if e.get("session") == sid and e.get("pm"):
                        return e["pm"]
        except OSError:
            pass
    try:
        cols = _columnas(db, "session_v2")
        parent = _fila_sesion(db, sid).get("parent_id") if "parent_id" in cols else None
    except ValueError:
        parent = None
    if parent:
        try:
            return pm_o_po(_destinatario(db, parent)) or _buzon(db, parent, "pm", None)
        except Exception:
            pass
    return pms[0] if pms else None


def _proyecto(directory: str | None) -> str | None:
    if not directory:
        return None
    partes = [p for p in directory.split(os.sep) if p]
    if ".scrum-worktrees" in partes:
        i = partes.index(".scrum-worktrees")
        if i + 2 < len(partes):
            return partes[i + 1]
        if i + 1 < len(partes):
            return partes[i + 1]
    return partes[-1] if partes else None


def _version() -> str:
    try:
        with open(os.path.join(os.path.dirname(os.path.abspath(__file__)),
                               "..", "SKILL.md"), encoding="utf-8") as f:
            texto = f.read()
    except OSError:
        return "desconocida"
    m = _VERSION.search(texto)
    return m.group(1) if m else "desconocida"


def _iso(ms) -> str | None:
    if ms is None:
        return None
    try:
        return datetime.datetime.fromtimestamp(ms / 1000).astimezone().isoformat(timespec="seconds")
    except (ValueError, OSError, OverflowError):
        return None


def _partes_tool(datos: dict) -> list[dict]:
    contenido = datos.get("content")
    if not isinstance(contenido, list):
        return []
    return [p for p in contenido if isinstance(p, dict) and p.get("type") == "tool"]


def _nombre_herramienta(parte: dict) -> str:
    nombre = parte.get("name") or parte.get("tool") or "?"
    if nombre in ("shell", "bash"):
        entrada = (parte.get("state") or {}).get("input") or {}
        cmd = entrada.get("command") if isinstance(entrada, dict) else None
        if isinstance(cmd, str) and cmd.split():
            return f"{nombre}:{cmd.split()[0]}"
    return str(nombre)


def _duracion_parte(parte: dict) -> float:
    t = parte.get("time") or {}
    try:
        if t.get("created") is not None and t.get("completed") is not None:
            return max(0.0, (t["completed"] - t["created"]) / 1000)
    except TypeError:
        pass
    return 0.0


def _evento(nombre: str, parte: dict) -> dict:
    """Evento F2 desde una parte tool: lo único que ven los detectores.

    `herramienta` = nombre base (`edit`, `shell`, ...); `error` = mensaje de
    `state.error` (o `metadata.error`), "" si la herramienta no falló.
    """
    estado = parte.get("state") or {}
    entrada = estado.get("input") or {}
    meta = estado.get("metadata") or {}
    contenido = estado.get("content") or []
    salida = " ".join(c.get("text", "") for c in contenido
                      if isinstance(c, dict) and isinstance(c.get("text"), str))
    err = estado.get("error", meta.get("error"))
    mensaje = err.get("message") if isinstance(err, dict) else err
    base = nombre.split(":")[0]
    cmd = entrada.get("command") if isinstance(entrada, dict) else None
    if base in ("shell", "bash") and isinstance(cmd, str):
        return {"comando": cmd, "salida": salida, "exit": meta.get("exit"),
                "herramienta": base, "error": str(mensaje or "")}
    resumen = json.dumps(entrada, sort_keys=True, ensure_ascii=False)[:120] \
        if isinstance(entrada, dict) else ""
    return {"comando": f"{nombre} {resumen}".strip(), "salida": salida,
            "exit": 0, "herramienta": nombre, "error": str(mensaje or "")}


def _errores_turno(datos: list[dict]) -> list[str]:
    """Tipos de `data.error` de los mensajes (el turno murió): punto único."""
    tipos = []
    for d in datos:
        if not isinstance(d, dict):
            continue
        err = d.get("error")
        tipo = err.get("type") if isinstance(err, dict) else None
        if isinstance(tipo, str) and tipo.strip():
            tipos.append(tipo)
    return tipos


def _firmas_sesion(sid: str, eventos: list[dict], errores: list[str],
                   compactados: int,
                   raiz_gestion: str | None) -> tuple[list[dict], int]:
    """Firmas F2 de una sesión (deterministas, re-calculables desde el .gz).

    Devuelve (firmas, primera_vez): `primera_vez` = 1 si el guard bloqueó
    exactamente una vez (funcionó a la primera, no es fricción).
    """
    out: list[dict] = []
    out += firmas.repeticion(eventos)
    out += firmas.error_herramienta(eventos)
    out += firmas.error_turno(errores)
    out += firmas.compactacion(compactados)
    primera = 0
    if raiz_gestion:
        try:
            with open(os.path.join(raiz_gestion, "inbox", ".bloqueos.log"),
                      encoding="utf-8") as fh:
                texto = fh.read()
            out += firmas.bloqueo_guard(texto, sid)
            primera = firmas.bloqueo_primera_vez(texto, sid)
        except OSError:
            pass
    return out, primera


def metricas(db: sqlite3.Connection, sid: str, raiz_gestion: str | None = None) -> dict:
    """Fila v1 de métricas de la sesión (sin hijas; el .gz sí las trae)."""
    ses = _fila_sesion(db, sid)
    titulo = ses.get("title")
    parent_id = ses.get("parent_id")
    ticket = _ticket(db, sid, titulo)
    rol = _rol(db, sid, titulo, parent_id)

    filas, mcols = _mensajes(db, sid)
    i_data = mcols.index("data") if "data" in mcols else -1
    i_type = mcols.index("type") if "type" in mcols else -1
    datos: list[dict] = []
    asistentes: list[dict] = []
    compactados = 0
    for r in filas:
        try:
            d = json.loads(r[i_data]) if i_data >= 0 else {}
            d = d if isinstance(d, dict) else {}
        except (ValueError, TypeError):
            d = {}
        datos.append(d)
        if i_type < 0 or r[i_type] == "assistant":
            asistentes.append(d)
        elif r[i_type] == "compaction":
            compactados += 1

    modelos: dict[str, int] = {}
    tok_in = tok_out = tok_reason = tok_cache = 0
    espera = 0.0
    llamadas = 0
    herramientas: dict[str, dict] = {}
    shell_mal = 0
    eventos: list[dict] = []
    for d in asistentes:
        modelo = d.get("model")
        mid = modelo.get("id") if isinstance(modelo, dict) else modelo
        if isinstance(mid, str):
            modelos[mid] = modelos.get(mid, 0) + 1
        toks = d.get("tokens") or {}
        tok_in += toks.get("input") or 0
        tok_out += toks.get("output") or 0
        tok_reason += toks.get("reasoning") or 0
        cache = toks.get("cache") or {}
        tok_cache += cache.get("read") or 0
        t = d.get("time") or {}
        if t.get("created") is not None and t.get("firstToken") is not None:
            espera += max(0.0, (t["firstToken"] - t["created"]) / 1000)
        for p in _partes_tool(d):
            llamadas += 1
            nombre = _nombre_herramienta(p)
            h = herramientas.setdefault(nombre, {"n": 0, "s": 0.0})
            h["n"] += 1
            h["s"] = round(h["s"] + _duracion_parte(p), 3)
            eventos.append(_evento(nombre, p))
            meta = (p.get("state") or {}).get("metadata") or {}
            if nombre.split(":")[0] in ("shell", "bash") and meta.get("exit") not in (None, 0):
                shell_mal += 1
    errores = _errores_turno(asistentes)

    if not (tok_in or tok_out or tok_reason or tok_cache):
        # la base mínima de tests no trae tokens en los mensajes: columnas de la sesión
        tok_in = ses.get("tokens_input") or 0
        tok_out = ses.get("tokens_output") or 0
        tok_reason = ses.get("tokens_reasoning") or 0
        tok_cache = ses.get("tokens_cache_read") or 0

    modelo = max(modelos, key=modelos.get) if modelos else ses.get("model")
    creado = ses.get("time_created")
    actualizado = ses.get("time_updated") or creado
    duracion = max(0, round(((actualizado or creado or 0) - (creado or 0)) / 1000)) \
        if creado else 0
    mes = datetime.datetime.fromtimestamp((creado or 0) / 1000).astimezone().strftime("%Y-%m") \
        if creado else datetime.datetime.now().astimezone().strftime("%Y-%m")
    firmas_sesion, primera_vez = _firmas_sesion(
        sid, eventos, errores, compactados, raiz_gestion)

    return {
        "gen_ai.conversation.id": sid,
        "titulo": titulo,
        "rol": rol,
        "ticket": ticket,
        "buzon": _buzon(db, sid, rol, raiz_gestion),
        "proyecto": _proyecto(ses.get("directory")),
        "gen_ai.request.model": modelo,
        "inicio": _iso(creado),
        "duracion_s": duracion,
        "gen_ai.usage.input_tokens": tok_in,
        "gen_ai.usage.output_tokens": tok_out,
        "gen_ai.usage.reasoning.output_tokens": tok_reason,
        "gen_ai.usage.cache_read.input_tokens": tok_cache,
        "espera_primer_token_s": round(espera, 3),
        "gen_ai.conversation.compacted": compactados,
        "gen_ai.invoke_agent.tool_calls": llamadas,
        "herramientas": herramientas,
        "shell_exit_no_cero": shell_mal,
        "bloqueo_primera_vez": primera_vez,
        "firmas": firmas_sesion,
        "archivo": f"{DIR}/{mes}/{sid}.jsonl.gz",
        "esquema": ESQUEMA,
        "relay_version": _version(),
    }


def _append_atomico(path: str, fila: dict) -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "a", encoding="utf-8") as f:
        f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        f.flush()
        os.fsync(f.fileno())


def archivar(db: sqlite3.Connection, raiz_gestion: str, sid: str) -> dict:
    """Archiva la sesión + hijas y agrega 1 fila a metricas.jsonl. Si falla, lanza."""
    if "session_v2" not in _tablas(db):
        raise ValueError("base sin tabla session_v2")
    _fila_sesion(db, sid)  # ValueError si no existe: no se borra nada
    ids = [sid] + _hijas(db, sid)

    cols_s = _columnas(db, "session_v2")
    tiene_msg = "session_message" in _tablas(db)
    cols_m = _columnas(db, "session_message") if tiene_msg else []

    lineas: list[str] = []
    for i in ids:
        fila = dict(zip(cols_s, db.execute("select * from session_v2 where id=?", (i,)).fetchone()))
        lineas.append(json.dumps({"tabla": "session_v2", "fila": fila}, ensure_ascii=False))
        if tiene_msg:
            orden = "seq" if "seq" in cols_m else "rowid"
            for m in db.execute(f"select * from session_message where session_id=? order by {orden}",
                                (i,)):
                f = dict(zip(cols_m, m))
                if isinstance(f.get("data"), str):
                    try:
                        f["data"] = _quitar_cifrado(json.loads(f["data"]))
                    except ValueError:
                        pass
                lineas.append(json.dumps({"tabla": "session_message", "fila": f},
                                         ensure_ascii=False))

    fila = metricas(db, sid, raiz_gestion)
    destino = os.path.join(raiz_gestion, fila["archivo"])
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    tmp = destino + ".tmp"
    with gzip.open(tmp, "wt", encoding="utf-8") as gz:
        gz.write("\n".join(lineas) + "\n")
    os.replace(tmp, destino)

    _append_atomico(os.path.join(raiz_gestion, DIR, "metricas.jsonl"), fila)
    return fila
