#!/usr/bin/env python3
"""Archivo de sesiones del núcleo, antes del borrado (épica DREAM, F1).

El núcleo es dueño de los DOS archivos que se escriben al archivar:

- `.sesiones/AAAA-MM/<id>.jsonl.gz`: las filas de la sesión y sus hijas, en un
  formato neutral (`{"tabla": ..., "fila": ...}`) que el dream ya sabe leer.
- `.sesiones/metricas.jsonl`: UNA fila con las MISMAS claves para todos los
  harness, con `esquema: 1`.

Los adapters solo traducen su formato al dato neutral que entrega el puerto
(base, transcript `.jsonl` o rollout); ninguna consulta ni nombre de harness
vive aquí. Lo que un harness no puede entregar se deja en `null` (nunca se
inventa) y se declara en su `AUSENTES`. Si algo falla, la excepción sube: quien
llama NO borra, para que no se pierda una sesión sin archivo.

Formato del dato neutral:

```
{"id": sid, "sesion": {"id", "parent_id", "titulo", "directorio",
                       "time_created", "time_updated", "model", "tokens_*"},
 "mensajes": [{"tipo": "user|assistant|compaction|...", "data": {...}}],
 "hijas": [{"id", "sesion": {...}, "mensajes": [...]}, ...]}
```

`tiempos` son milisegundos desde época, como los ven los adapters; `data` es
ya un objeto JSON (cada adapter decodifica su propio formato).
"""
from __future__ import annotations

import datetime
import glob
import gzip
import json
import os
import re

from core import paths as _paths  # rutas del repo: sin __file__ propio tras el movimiento

import core.signatures as firmas
from core import rust_puente as _puente
from core import records as _records  # CORTE-CAPAS-FONDO R3: lecturas de capa 0

DIR = ".sesiones"
ESQUEMA = 1
# AGENT-RELAY-REGISTRO: alta de roles por sesión. Las filas viven en la gestión
# (estado vivo, nunca versionado) y llevan el id de sesión; `visible` es la única
# proyección que se muestra (sin ids, rutas ni contenido de buzones).
REGISTRO = "registro.jsonl"
CAMPOS_VISIBLES = ("rol", "buzon", "harness", "hash")

_TO_DEV = re.compile(r"TO:\s*dev\s+([\w-]+)", re.IGNORECASE)
_TITLE_DEV = re.compile(r"dev\s+([\w-]+)", re.IGNORECASE)
_VERSION = re.compile(r"^\s*version:\s*(\S+)", re.MULTILINE)

# Claves canónicas: la fila las tiene TODAS, para cualquier harness.
CAMPOS = (
    "gen_ai.conversation.id", "titulo", "rol", "ticket", "buzon", "harness",
    "proyecto", "gen_ai.request.model", "inicio", "duracion_s", "fin",
    "gen_ai.usage.input_tokens", "gen_ai.usage.output_tokens",
    "gen_ai.usage.reasoning.output_tokens", "gen_ai.usage.cache_read.input_tokens",
    "espera_primer_token_s", "gen_ai.conversation.compacted",
    "gen_ai.invoke_agent.tool_calls", "herramientas", "shell_exit_no_cero",
    "bloqueo_primera_vez", "firmas", "archivo", "esquema", "relay_version",
)


def _quitar_cifrado(obj):
    """Saca el razonamiento cifrado (D-4): no es legible y no comprime."""
    if isinstance(obj, dict):
        return {k: _quitar_cifrado(v) for k, v in obj.items() if k != "reasoningEncryptedContent"}
    if isinstance(obj, list):
        return [_quitar_cifrado(v) for v in obj]
    return obj


def _texto_usuario(data) -> str:
    try:
        datos = data if isinstance(data, dict) else json.loads(data)
    except (ValueError, TypeError):
        return data if isinstance(data, str) else ""
    if not isinstance(datos, dict):
        return ""
    partes = datos.get("content") if isinstance(datos.get("content"), list) else []
    return datos.get("text") or "".join(c.get("text", "") for c in partes if isinstance(c, dict))


def _primer_usuario(mensajes: list) -> str:
    for m in mensajes:
        if m.get("tipo") == "user":
            return _texto_usuario(m.get("data"))
    return ""


def _destinatario(mensajes: list) -> str | None:
    texto = _primer_usuario(mensajes)
    m = re.match(r"[\s\"'`]*TO:\s*([\w-]+(?:\.[\w-]+)*)", texto) or \
        re.match(r"[\s\"'`]*[Ee]res\s+(?:(?:el|la)\s+)?((?:PM|Director)-[\w.-]+|PO)(?![\w-]|\.[\w-])", texto)
    return m.group(1) if m else None


def _firmantes(mensajes: list) -> set[str]:
    firma = re.compile(r"inbox\.py\s+send\b[^\n;&|]*?--from[=\s]+[\"']?([\w.-]+)")
    out: set[str] = set()
    for m in mensajes:
        if m.get("tipo") != "assistant":
            continue
        datos = m.get("data")
        contenido = datos.get("content") if isinstance(datos, dict) else None
        for c in contenido if isinstance(contenido, list) else []:
            cmd = ((c.get("state") or {}).get("input") or {}).get("command") \
                if isinstance(c, dict) else None
            if isinstance(cmd, str):
                out.update(firma.findall(cmd))
    return out


def _ticket(ses: dict, mensajes: list) -> str | None:
    m = _TITLE_DEV.search(ses.get("titulo") or "")
    if m:
        return m.group(1)
    m = _TO_DEV.search(_primer_usuario(mensajes))
    return m.group(1) if m else None


def _ficha(buzon: str) -> dict:
    """Role card from the binary (`despertar.wakeup_roles`, default root).

    Same base as the old `roles.*` calls without `base`: the gestion of this
    checkout (`roles._raiz_por_defecto`). The op fails on broken config,
    like `roles.po` did; the caller decides.
    """
    import core.config as gestion
    base = gestion.raiz_gestion(str(_paths.REPO))
    return _puente.llamar("motor", {"op": "despertar.wakeup_roles",
                                   "base": os.path.abspath(base),
                                   "buzon": buzon or ""})


def _po() -> str:
    """PO mailbox (`roles.po()` without `base`)."""
    return _ficha("")["po"]


def _es_pm(buzon: str | None) -> bool:
    """Managed mailbox (`roles.es_pm` without `base`): the PO or `PM-*`."""
    return bool(buzon) and (buzon == _po() or buzon.startswith("PM-"))


def _rol(ses: dict, mensajes: list) -> str:
    if ses.get("parent_id") is not None:
        return "dev"
    titulo = ses.get("titulo")
    if titulo and titulo.strip().lower().startswith("dev"):
        return "dev"
    if _ticket(ses, mensajes):
        return "dev"
    dest = _destinatario(mensajes)
    if dest == _po() or (titulo or "").strip() == _po():
        return "po"
    if dest and (_es_pm(dest) or dest.startswith("Director-")):
        return "pm"
    if dest == "dev":
        return "dev"
    firmas_ = _firmantes(mensajes)
    if _po() in firmas_:
        return "po"
    if any(_es_pm(f) for f in firmas_):
        return "pm"
    return "pm"


def _buzon(ses: dict, mensajes: list, rol: str, raiz_gestion: str | None,
           padres: list | None = None) -> str | None:
    dest = _destinatario(mensajes)
    firmas_ = _firmantes(mensajes)
    pms = sorted(f for f in firmas_ if _es_pm(f) and f != _po())

    def pm_o_po(nombre: str | None) -> str | None:
        if _es_pm(nombre):
            return nombre
        return None

    if rol in ("pm", "po"):
        return pm_o_po(dest) or (pms[0] if pms else (_po() if _po() in firmas_ else None))
    # dev: 1) registro de lanzamiento, 2) sesión padre, 3) firmantes
    if raiz_gestion:
        for e in _records.launch_records(os.path.join(raiz_gestion, "inbox")):
            if e.get("session") == ses.get("id") and e.get("pm"):
                return e["pm"]
    if ses.get("parent_id"):
        candidatos = [h for h in (padres or []) if h.get("id") == ses["parent_id"]]
        if candidatos:
            padre = candidatos[0]
            return pm_o_po(_destinatario(padre.get("mensajes") or [])) \
                or _buzon(padre.get("sesion") or {}, padre.get("mensajes") or [], "pm", None)
    return pms[0] if pms else None


def _harness(ses: dict, rol: str, buzon: str | None, raiz_gestion: str | None,
             declarado=None) -> str | None:
    """Harness de la sesión, leído SIEMPRE de un dato (PULSO-TOKENS).

    Ningún nombre de harness vive en el núcleo: primero lo que el adapter
    declare en el dato neutral, después el registro de lanzamiento (misma
    línea que da el buzón del dev) y, para PO/PM, el registro de sesiones
    persistentes. Sin dato, `None` — nunca se inventa un nombre.
    """
    if isinstance(declarado, str) and declarado:
        return declarado
    if not raiz_gestion:
        return None
    sid = ses.get("id")
    if rol == "dev" and sid:
        for e in _records.launch_records(os.path.join(raiz_gestion, "inbox")):
            if e.get("session") == sid and e.get("harness"):
                return e["harness"]
    if buzon:
        try:
            entrada = _records.sesiones(
                os.path.join(raiz_gestion, "inbox")).get(buzon) or {}
            if isinstance(entrada, dict) and isinstance(entrada.get("harness"), str):
                return entrada["harness"]
        except (OSError, ValueError):
            pass
    return None


def _proyecto(directory: str | None) -> str | None:
    if not directory:
        return None
    partes = [p for p in directory.split(os.sep) if p]
    if ".scrum-worktrees" in partes:
        i = partes.index(".scrum-worktrees")
        return partes[i + 1] if i + 1 < len(partes) else None
    return partes[-1] if partes else None


def _version() -> str:
    try:
        with open(_paths.ruta("SKILL.md"), encoding="utf-8") as f:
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
    except (ValueError, OSError, OverflowError, TypeError):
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
    """Evento F2 desde una parte tool: lo único que ven los detectores."""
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
                   compactados: int, raiz_gestion: str | None) -> tuple[list[dict], int]:
    """Firmas F2 de una sesión (deterministas, re-calculables desde el .gz)."""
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


def metricas(datos: dict, raiz_gestion: str | None = None) -> dict:
    """Fila v1 con TODAS las claves, desde lo que el puerto entregó."""
    ses = datos.get("sesion") if isinstance(datos.get("sesion"), dict) else {}
    mensajes = [m for m in (datos.get("mensajes") or []) if isinstance(m, dict)]
    asistentes = [m.get("data") for m in mensajes
                  if m.get("tipo") == "assistant" and isinstance(m.get("data"), dict)]
    compactados = sum(1 for m in mensajes if m.get("tipo") == "compaction")
    sid = ses.get("id") or datos.get("id")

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

    if not (tok_in or tok_out or tok_reason or tok_cache):
        # los mensajes pueden no traer tokens: columnas de la sesión, si las hay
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
    titulo = ses.get("titulo")
    rol = datos.get("rol") or _rol(ses, mensajes)
    ticket = datos.get("ticket", None)
    if ticket is None:
        ticket = _ticket(ses, mensajes)
    buzon = datos.get("buzon", None)
    if buzon is None:
        buzon = _buzon(ses, mensajes, rol, raiz_gestion, datos.get("padres"))
    firmas_sesion, primera_vez = _firmas_sesion(
        sid, eventos, _errores_turno(asistentes), compactados, raiz_gestion)

    return {
        "gen_ai.conversation.id": sid,
        "titulo": titulo,
        "rol": rol,
        "ticket": ticket,
        "buzon": buzon,
        "harness": _harness(ses, rol, buzon, raiz_gestion, datos.get("harness")),
        "proyecto": _proyecto(ses.get("directorio")),
        "gen_ai.request.model": modelo,
        "inicio": _iso(creado),
        "duracion_s": duracion,
        "fin": _iso(creado + duracion * 1000) if creado else None,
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


def datos_desde_tablas(sesiones: list[dict], mensajes: list[dict], sid: str) -> dict:
    """Traducción genérica de filas de tabla al dato neutral (lo hace el adapter).

    `sesiones` y `mensajes` son listas de dicts con las columnas crudas que el
    harness expone; aquí solo se reordenan, sin nombrar ningún harness ni tabla.
    """
    por_sesion: dict = {}
    for m in mensajes:
        por_sesion.setdefault(m.get("session_id"), []).append(m)

    def neutral(s):
        sid_ = s.get("id")
        return {"id": sid_, "sesion": {
            "id": sid_, "parent_id": s.get("parent_id"), "titulo": s.get("title"),
            "directorio": s.get("directory"), "time_created": s.get("time_created"),
            "time_updated": s.get("time_updated"), "model": s.get("model"),
            "tokens_input": s.get("tokens_input"), "tokens_output": s.get("tokens_output"),
            "tokens_reasoning": s.get("tokens_reasoning"),
            "tokens_cache_read": s.get("tokens_cache_read")},
            "mensajes": [{"tipo": m.get("type"), "data": _json(m.get("data"))}
                         for m in por_sesion.get(sid_, [])]}

    todas = [neutral(s) for s in sesiones if isinstance(s, dict)]
    indexed = {p["id"]: p for p in todas}
    for p in todas:
        padre = p["sesion"].get("parent_id")
        p["padres"] = [indexed[padre]] if padre in indexed else []
    actual = indexed.get(sid)
    if actual is None:
        raise KeyError(f"sesión desconocida: {sid}")
    datos = dict(actual)
    # Hijas recursivas, como el archivo de antes del puerto (nietas incluidas).
    hijas, frente = [], [sid]
    while frente:
        frente = [p["id"] for p in todas if p["sesion"].get("parent_id") in frente
                  and p["id"] != sid and p not in hijas]
        hijas += [indexed[i] for i in frente]
    datos["hijas"] = hijas
    return datos


def _json(valor):
    if isinstance(valor, str):
        try:
            return json.loads(valor)
        except ValueError:
            return valor
    return valor


def _lineas(datos: dict) -> list[str]:
    """Filas neutrales del .gz: la sesión pedida y todas sus hijas."""
    out: list[str] = []
    partes = [datos] + [h for h in (datos.get("hijas") or []) if isinstance(h, dict)]

    def una(parte):
        ses = parte.get("sesion") if isinstance(parte.get("sesion"), dict) else {}
        sid = ses.get("id") or parte.get("id")
        out.append(json.dumps({"tabla": "sesion", "fila": ses}, ensure_ascii=False))
        for m in parte.get("mensajes") or []:
            if not isinstance(m, dict):
                continue
            fila = {"session_id": sid, "type": m.get("tipo"),
                    "data": _quitar_cifrado(m.get("data"))}
            out.append(json.dumps({"tabla": "session_message", "fila": fila},
                                  ensure_ascii=False))

    for parte in partes:
        una(parte)
    return out


def _append_atomico(path: str, fila: dict) -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "a", encoding="utf-8") as f:
        f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        f.flush()
        os.fsync(f.fileno())


def archivar(datos: dict, raiz_gestion: str, sid: str) -> dict:
    """Escribe el .gz y la fila de métricas. Si falla, lanza (no se borra nada)."""
    fila = metricas(datos, raiz_gestion)
    destino = os.path.join(raiz_gestion, fila["archivo"])
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    tmp = destino + ".tmp"
    with gzip.open(tmp, "wt", encoding="utf-8") as gz:
        gz.write("\n".join(_lineas(datos)) + "\n")
    os.replace(tmp, destino)

    _append_atomico(os.path.join(raiz_gestion, DIR, "metricas.jsonl"), fila)
    return fila


# --- AGENT-RELAY-REGISTRO: quién es quién, sin datos privados ----------------
# El registro privado guarda el id de sesión para poder exigirlo en cada acción;
# la proyección `visible` lo quita. Un solo punto de lectura/escritura.

def ruta_registro(raiz_gestion: str) -> str:
    """Ruta del registro de sesiones bajo la raíz de la gestión."""
    return os.path.join(raiz_gestion, DIR, REGISTRO)


def registrados(raiz_gestion: str) -> list[dict]:
    """Filas privadas del registro; una línea rota se salta, no vacía el resto."""
    try:
        with open(ruta_registro(raiz_gestion), encoding="utf-8") as fh:
            lineas = fh.readlines()
    except OSError:
        return []
    out = []
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict):
            out.append(fila)
    return out


def rol_normalizado(rol) -> str:
    """Un solo rol por capitalización: `PO` y `po` son el mismo rol."""
    return str(rol or "").strip().lower()


def es_dev(rol) -> bool:
    """Los roles de dev son `dev` o `dev-<ticket>`."""
    normalizado = rol_normalizado(rol)
    return normalizado == "dev" or normalizado.startswith("dev-")


def sesiones_archivadas(raiz_gestion: str) -> set[str]:
    """Ids con `.jsonl.gz`: la sesión terminó, su fila ya no cuenta.

    `archivar` escribe el archivo cuando la sesión muere, así que es una señal
    de disco: no necesita harness ni sesión viva para decidirlo.
    """
    sufijo = ".jsonl.gz"
    # Solo las carpetas de mes: otros subdirectorios de `.sesiones/` también
    # guardan `.gz` de logs y no son archivos de sesión.
    meses = "[0-9][0-9][0-9][0-9]-[0-9][0-9]"
    return {os.path.basename(path)[:-len(sufijo)]
            for path in glob.glob(os.path.join(raiz_gestion, DIR, meses, "*" + sufijo))}


def registrar(raiz_gestion: str, *, rol: str, hash: str, buzon=None,
              harness=None, sesion=None) -> dict:
    """Upsert by (session, normalized role): a dev never keeps the PO mailbox.

    Re-registering with the current hash lifts the rejection; atomic fsync write.
    """
    rol = rol_normalizado(rol)
    previas = registrados(raiz_gestion)
    if es_dev(rol):
        po = next((f.get("buzon") for f in previas if rol_normalizado(f.get("rol")) == "po"), None)
        if buzon is not None and buzon == po:
            raise ValueError("a dev never registers with the PO mailbox (%r)" % (po,))
        buzon = None
    fila = {"rol": rol, "hash": str(hash), "buzon": buzon,
            "harness": harness, "sesion": sesion}
    otras = [f for f in previas
             if not (f.get("sesion") == sesion and rol_normalizado(f.get("rol")) == rol)]
    destino = ruta_registro(raiz_gestion)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    tmp = destino + ".tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        for actual in otras + [fila]:
            fh.write(json.dumps(actual, ensure_ascii=False, sort_keys=True) + "\n")
        fh.flush()
        os.fsync(fh.fileno())
    os.replace(tmp, destino)
    return fila


def visible(raiz_gestion: str) -> list[dict]:
    """Quién es quién: rol, buzón, harness y hash. Sin ids de sesión, rutas ni contenido."""
    return [{campo: fila.get(campo) for campo in CAMPOS_VISIBLES}
            for fila in registrados(raiz_gestion)]
