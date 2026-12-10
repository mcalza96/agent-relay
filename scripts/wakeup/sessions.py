"""Identidad persistente de las sesiones principales de Agent Relay.

PUENTE RUST-55: el registro vive en el binario (`relay sesiones`,
`relay-harness::sesiones`); aqui queda la misma API y cada decision sale
del `relay` por `core/rust_puente.py`. Sin logica: la evidencia (buzon,
tienda, config) se reune aqui y los efectos de proceso (crear sesion,
renovar, despertar) los ejecutan los llamadores.
"""
from contextlib import contextmanager
import datetime
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import uuid

import core.config as gestion
import wakeup.wake_core as despertar_nucleo
from core.records import REGISTRO_SESIONES
from core import rust_puente as _puente


def _ahora_iso() -> str:
    return datetime.datetime.now().astimezone().isoformat()


def _operar(operacion: str, carga: dict):
    """Una decision del registro; el `ValueError` trae el mensaje Python integro."""
    respuesta = _puente.llamar(f"sesiones {operacion}", carga)
    if isinstance(respuesta, dict) and "error" in respuesta:
        raise ValueError(respuesta["error"])
    return respuesta


def _anotar_relevo(root: str, pm: str, old: str, new: str) -> None:
    """El relevo deja en `.wakes.log` el ID anterior y el nuevo (SESION-RELEVADA):
    es la trazabilidad de qué sesión quedó vigente. Importación tardía: este
    módulo lo usa el driver propio y `despertar_nucleo` es solo stdlib."""
    import wakeup.wake_core as despertar_nucleo
    despertar_nucleo.registrar(root, pm, f"relevo {old} -> {new}")


REGISTRY = REGISTRO_SESIONES


def _propio():
    """Harness declarado en la config, importado tarde para no cerrar ciclos."""
    import harness
    return harness.propio()


_TABLA = None


def _tabla_sesiones():
    """Tabla declarada por las MARCAS del puerto del harness propio."""
    global _TABLA
    if _TABLA is None:
        import harness as puerto
        from worktree.state import ADAPTERS
        _TABLA = next((str(m) for m in getattr(puerto.cargar(ADAPTERS, _propio()), "MARCAS", ())
                       if re.fullmatch(r"session_[a-z0-9_]+", str(m))), None)
        if not _TABLA: raise ValueError("sin tabla de sesiones declarada por el puerto")
    return _TABLA


def managed(pm: str) -> bool:
    """¿ Este buzón tiene sesión gestionada? La regla vive en Rust.

    Incluye los buzones declarados para roles con sesión (`po`, `tecnica`),
    no solo al PO y las líneas `PM-`: un buzón técnico propio se despierta
    sin convertirse en PM (no lanza ni recibe tickets).
    """
    return bool(despertar_nucleo.ficha(pm)["gestionada"])


def _mostrar(root: str) -> dict:
    return _operar("show", {"op": "show", "root": root})["records"]


def registry(root: str) -> dict:
    """La proyección del registro; la única definición vive en el binario."""
    return _mostrar(root)


@contextmanager
def locked(root: str):
    # El candado vive aqui (como `wake_core.candado_buzon`): el flock lo toma
    # este proceso durante todo el tramo critico, aunque cada operacion corra
    # en el binario; las escrituras siguen siendo reemplazos atomicos.
    root = gestion.buzon(root)  # nunca abre un lock fuera del buzón
    with open(Path(root, ".pm-sessions.lock"), "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def save(root: str, records: dict) -> None:
    _operar("save", {"op": "save", "root": root, "records": records})


def home(directory, root: str) -> bool:
    """La sesión de un PM vive en el checkout principal de la app, donde el dueño la ve.

    El checkout principal tiene una carpeta .git y declara su gestión (.agent-relay/ o
    SCRUM_GESTION) apuntando a este buzón. La carpeta de gestión no declara nada: un PM
    nacido ahí (PM-nucleo en portafolio-gestion, 2026-11-13) no aparece en la lista de
    sesiones del proyecto, y sus subagentes heredan el mismo directorio.
    """
    declarada = gestion.declarada(directory) if directory else None
    return bool(_operar("home", {"op": "home",
                                "has_git": bool(directory) and os.path.isdir(os.path.join(directory, ".git")),
                                "declared_inbox": gestion.inbox_root(directory) if declarada else None,
                                "root": root})["home"])


def exists(db, sid: str) -> bool:
    # Evidencia del puerto (RUST-91B la porta con el driver): la decision
    # (`current`) si sale del binario.
    return db.execute(f"select 1 from {_tabla_sesiones()} where id = ? and parent_id is null "
                      "and time_archived is null", (sid,)).fetchone() is not None


def eligible(db, root: str, sid: str) -> bool:
    # Evidencia del puerto + regla `home` del binario (RUST-91B la porta entera).
    row = db.execute(f"select directory from {_tabla_sesiones()} where id = ? and parent_id is null "
                     "and time_archived is null", (sid,)).fetchone()
    return row is not None and home(row[0], root)


def current(db, root: str, pm: str) -> str | None:
    entry = _mostrar(root).get(pm, {})
    if not isinstance(entry, dict) or not entry.get("id"):
        # El Python histórico levantaba `AttributeError` con una entrada plana;
        # sin prueba de elegibilidad no hay sesión vigente (fail-closed).
        return None
    return _operar("current", {"op": "current", "entry": entry,
                               "eligible": eligible(db, root, entry.get("id"))}).get("sid")


def sesion(root: str, pm: str, harness: str) -> str | None:
    """Id de la sesion del buzon en ese harness, o None (chokepoint EJEC-0H).

    Plano o sin harness = el propio.
    """
    return _operar("session", {"op": "session", "root": root, "buzon": pm,
                               "harness": harness, "own": _propio()}).get("sid")


def api(binary, operation, sid=None, data=None, params=None):
    # Efecto puro (subprocess al CLI del puerto), igual que `CliApi` en Rust:
    # sin decision, el binario lo ejecuta tal cual.
    return _operar("api", {"op": "api", "binary": binary, "operation": operation,
                           "sid": sid, "data": json.dumps(data, ensure_ascii=False) if data is not None else None,
                           "params": params or {}})["data"]


def configure(db, root, pm, *, create, candidates, busy, adopt=None, replace=None):
    if not managed(pm):
        raise ValueError("usa el buzón PO o PM-<línea>")
    with locked(root):
        records = _mostrar(root)
        entry = records.get(pm, {})
        previous = entry.get("id") if isinstance(entry, dict) else None
        creating = bool(isinstance(entry, dict) and entry.get("creating"))
        propio = _propio()
        cands = list(candidates(db, root, pm))
        elegibles = [s for s in cands if eligible(db, root, s)]
        respuesta = _operar("plan", {"op": "plan", "buzon": pm,
                                     "managed": True, "previous": previous,
                                     "creating": creating,
                                     "replaces": entry.get("replaces") if isinstance(entry, dict) else None,
                                     "adopt": adopt, "replace": replace,
                                     "replace_exists": exists(db, replace) if replace is not None else False,
                                     "replace_busy": busy(db, replace) if replace is not None else False,
                                     "previous_eligible": eligible(db, root, previous) if previous and not creating else False,
                                     "eligible_readers": elegibles,
                                     "taken": any(box != pm and (record.get("id") if isinstance(record, dict) else None) == adopt
                                                  for box, record in records.items()) if adopt is not None else False,
                                     "adopt_eligible": adopt in elegibles if adopt is not None else False,
                                     "candidates": cands,
                                     "fresh": "ses_" + uuid.uuid4().hex})
        decision = respuesta.get("decision")
        if decision == "keep":
            return respuesta["sid"]
        if decision == "adopt":
            # La adopción ya acreditó elegibilidad: verifica en falso y liga,
            # auditando `Registered` (o `Rotated` con `--reemplazar`).
            sid = respuesta["sid"]
            _operar("finish", {"op": "finish", "root": root, "buzon": pm,
                               "harness": propio, "sid": sid, "replace": replace,
                               "eligible_now": True, "at": _ahora_iso()})
            if replace is not None:
                _anotar_relevo(root, pm, replace, sid)
            return sid
        if decision == "stage":
            sid = respuesta["sid"]
            _operar("stage", {"op": "stage", "root": root, "buzon": pm, "harness": propio,
                              "sid": sid, "replace": replace,
                              "replaces": entry.get("replaces") if isinstance(entry, dict) else None})
            if not eligible(db, root, sid):
                raise RuntimeError(f"alta pendiente para {sid}. Repite el mismo comando para verificarla")
            create(sid, pm)
            # `finish` verifica de nuevo y liga, auditando `Registered`/`Rotated`.
            _operar("finish", {"op": "finish", "root": root, "buzon": pm,
                               "harness": propio, "sid": sid, "replace": replace,
                               "eligible_now": eligible(db, root, sid), "at": _ahora_iso()})
            if replace is not None:
                _anotar_relevo(root, pm, replace, sid)
            return sid
        raise ValueError(respuesta["error"])


def _tiene_no_leidos(root: str, buzon: str) -> bool:
    """¿Hay no leídos? Vía `inbox leer` (lectura pura: el nativo no marca
    vistos al leer —verificado en relay-notify/src/mailbox.rs `read()`—;
    el marcaje vive en `inbox ack`/`traza`, que aquí no se tocan).

    Sin par estructurado existente se usa el texto: `leer` sin `--todos`
    devuelve `"{pm}: no unread messages."` (mismo literal en
    relay-notify/src/format.rs y el viejo `store.read`) cuando no hay.
    """
    try:
        texto = _puente.llamar("inbox", {"accion": "leer", "root": root,
                                         "pm": buzon}).get("texto", "")
    except Exception:
        return False
    return not texto.strip().endswith("no unread messages.")


def rotar_sobre_tope(root, buzon, sid, cache, *, puerto, renovar,
                     despertar=None, tope=None) -> bool:
    """Decide si la sesión de un PM sobre el tope se renueva (M-2311).

    Fail-closed: sin muestra de tokens, sin sesión observable en el puerto, sin
    estado `inactiva`, con un despertar en curso o con un relevo que no cambia
    el id no se rota. Solo buzones gestionados que sean PM: nunca el PO ni una
    sesión interactiva. La sesión vieja queda en la base para trazabilidad.

    `puerto` es el `Harness` público (`estado`, `sesiones`); `renovar` es su
    método público de relevo y devuelve el id nuevo. `tope` llega de `[topes]`
    del proyecto (M-2330): sin umbral no se rota. `despertar` entrega el
    anclaje y los no leídos a la sesión nueva.
    """
    ficha = despertar_nucleo.ficha(buzon)
    try:
        estado = puerto.estado(sid)
        presentes = {f.get("id") for f in (puerto.sesiones(root) or [])
                     if isinstance(f, dict)}
    except Exception:
        return False
    with despertar_nucleo.candado_buzon(root, buzon) as libre:
        decision = _operar("should-rotate", {"op": "should-rotate",
                                             "managed": bool(ficha["gestionada"]),
                                             "is_pm": bool(ficha["es_pm"]),
                                             "is_po": buzon == despertar_nucleo.po(root),
                                             "cache": cache if isinstance(cache, int) and not isinstance(cache, bool) else None,
                                             "top": float(tope) if isinstance(tope, (int, float)) and not isinstance(tope, bool) else None,
                                             "state": estado.get("estado") if isinstance(estado, dict) else "",
                                             "present": sid in presentes,
                                             "free": bool(libre)})
        if not decision["rotate"]:
            return False
        try:
            nueva = renovar(root, buzon, sid)
        except Exception:
            return False
    if not nueva or nueva == sid:
        return False
    despertar_nucleo.registrar(root, buzon, f"pm-rotado {sid} -> {nueva} cache={cache}")
    if despertar is not None and _tiene_no_leidos(root, buzon):
        try:
            despertar(root, buzon)
        except Exception:
            pass  # el relevo ya quedó registrado; el watcher reintentará el wake
    return True
