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
import re
from pathlib import Path
import subprocess

import core.config as gestion
import wakeup.wake_core as despertar_nucleo
from core.records import REGISTRO_SESIONES
from core import rust_puente as _puente


def _operar(operacion: str, carga: dict):
    """Una decision del registro; el `ValueError` trae el mensaje Python integro."""
    respuesta = _puente.llamar(f"sesiones {operacion}", carga)
    if isinstance(respuesta, dict) and "error" in respuesta:
        raise ValueError(respuesta["error"])
    return respuesta


REGISTRY = REGISTRO_SESIONES


def _propio():
    """Harness declarado en la config, importado tarde para no cerrar ciclos."""
    import harness
    return harness.propio()


def _tabla_sesiones():
    # Canonical table lives in the binary (relay-harness/src/sesion.rs).
    return "session_v2"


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


# --- Identidad por registro (RUST-93B2-HUBS): mudada de `messaging.mailbox` ---
#
# `relay quien` y el hook la usan; sin gestión es ValueError, nunca una ruta
# inventada. `roles.es_buzon_gestionado` nace de la ficha nativa
# (`wake_core.ficha(... )["gestionada"]`); el resto es idéntico.

_READ = re.compile(r"inbox\.py\s+read\s+(?P<root>\"[^\"]+\"|'[^']+'|\S+)\s+(?P<pm>[\w.-]+)(?![\w.-])")


def _texto_usuario(fila) -> str:
    try:
        datos = json.loads(fila[0]) if fila else {}
    except (ValueError, TypeError):
        return fila[0] if fila else ""
    if not isinstance(datos, dict):
        return ""
    partes = datos.get("content") if isinstance(datos.get("content"), list) else []
    return datos.get("text") or "".join(c.get("text", "") for c in partes if isinstance(c, dict))


def _commands(data: str) -> list[str]:
    try:
        content = json.loads(data).get("content") or []
    except (ValueError, AttributeError):
        return []
    found = []
    for c in content if isinstance(content, list) else []:
        cmd = ((c.get("state") or {}).get("input") or {}).get("command") if isinstance(c, dict) else None
        if isinstance(cmd, str):
            found.append(cmd)
    return found


def _firmantes_de(turno: dict) -> set[str]:
    from core.receipt_contract import plano as _plano
    firma = re.compile(r"inbox\.py\s+send\b[^\n;&|]*?--from[=\s]+[\"']?([\w.-]+)")
    out = set()
    for valor in (turno.get("firmantes") or []):
        if "--from" in valor:
            out.update(_plano(n) for n in firma.findall(valor))
        else:
            out.add(_plano(valor))
    return out


def _destinatario_de(prompt: str) -> str | None:
    respuesta = _puente.llamar("notice", {"op": "identidad.destinatario",
                                          "prompt": prompt or ""})
    return respuesta.get("buzon")


def _named_mailbox(path: str) -> str | None:
    repo = os.path.abspath(path)
    while not os.path.isdir(repo):
        repo = os.path.dirname(repo)
    while repo != os.path.dirname(repo) and not os.path.exists(os.path.join(repo, ".git")):
        repo = os.path.dirname(repo)
    if gestion is None or not os.path.exists(os.path.join(repo, ".git")):
        return None
    return os.path.abspath(gestion.inbox_root(repo))


def _sesiones_store(db_path=None) -> list[dict]:
    """Live sessions from the binary (`relay store`, RUST-91B).

    The own harness scopes the read (another harness never owned this
    store; the deleted driver raised for it). Without config there is no
    own harness, so nothing lists — like the old `LookupError` path.
    """
    try:
        propio = _propio()
    except Exception:
        return []
    try:
        from core import rust_puente
        carga: dict = {"op": "sesiones", "harness": propio}
        if db_path:
            carga["db"] = str(db_path)
        respuesta = rust_puente.llamar("store", carga)
        filas = respuesta.get("sesiones", [])
        return [f for f in filas if isinstance(f, dict) and f.get("id")]
    except Exception:
        return []


def _buzon_por_sesion(root: str, sesion: str, db_path=None) -> tuple[str | None, bool]:
    from messaging.launch_queue import (contexto_reclamo_puerto,
                                        turno_puerto)
    from core.receipt_contract import plano as _plano, inbox_mailboxes as _cajas
    sesion = (sesion or "").strip()
    if not sesion:
        return None, False
    ctx = contexto_reclamo_puerto(root, sesion)
    if ctx is None:
        turno = turno_puerto(root, sesion)
    else:
        turno = {"primer_prompt": _texto_usuario(ctx.get("primera")),
                 "prompt": _texto_usuario(ctx.get("ultima")),
                 "firmantes": [cmd for fila in ctx.get("firmantes") or []
                               for cmd in _commands(fila[0]) if "--from" in cmd],
                 "directorio": ctx.get("directorio") or "",
                 "shell": [cmd for fila in ctx.get("lecturas") or []
                           for cmd in _commands(fila[0])]}
    if not turno:
        return None, False
    a = _destinatario_de(turno.get("primer_prompt") or turno.get("prompt") or "")
    permitidos = ({a} if a else set()) | _firmantes_de(turno)
    real = os.path.realpath(root)
    cajas = set(_cajas(root))
    cwd = turno.get("directorio") or ""
    for s in _sesiones_store(db_path):
        if s.get("id") == sesion and s.get("directorio"):
            cwd = s["directorio"]
            break
    for cmd in reversed(turno.get("shell") or []):
        if not isinstance(cmd, str):
            continue
        m = _READ.search(cmd)
        if not m:
            continue
        pm = _plano(m.group("pm"))
        if pm not in cajas:
            continue
        if permitidos and pm not in permitidos:
            continue
        path = os.path.join(cwd or "", os.path.expanduser(m.group("root").strip("'\"")))
        if real == os.path.realpath(path):
            return pm, bool(permitidos)
        named = _named_mailbox(path)
        if named and real == os.path.realpath(named):
            return pm, bool(permitidos)
    return None, bool(permitidos)


def buzon_propio(root: str, titulo=None, sesion=None, db_path=None) -> str | None:
    """Buzón propio: registro, env, última lectura con identidad, título."""
    from core.records import sesiones as _sesiones
    from core.receipt_contract import plano as _plano, inbox_mailboxes as _cajas
    records = _sesiones(root) if sesion else None
    if records is not None:
        for pm, entry in records.items():
            if entry["id"] == sesion and not entry.get("creating"):
                return pm
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env:
        return env
    if sesion:
        try:
            cand, con_identidad = _buzon_por_sesion(root, sesion, db_path)
        except Exception:
            cand, con_identidad = None, False
        if cand:
            try:
                gestionada = bool(despertar_nucleo.ficha(cand, root)["gestionada"])
            except Exception:
                gestionada = False
            return None if records is not None and gestionada else cand
        if con_identidad:
            return None
    titulo = (titulo or "").strip()
    if records is not None and titulo:
        try:
            if bool(despertar_nucleo.ficha(_plano(titulo), root)["gestionada"]):
                return None
        except Exception:
            pass
    return titulo if titulo in _cajas(root) else None


def identidad(cwd: str, sesion=None) -> tuple[str, str | None]:
    """(carpeta de buzones, buzón propio) de una sesión que vive en `cwd`."""
    r = subprocess.run(["git", "rev-parse", "--show-toplevel"], cwd=cwd,
                       capture_output=True, text=True)
    top = r.stdout.strip()
    if r.returncode != 0 or not top or gestion is None:
        raise ValueError(f"{cwd} no está en un repositorio con gestión")
    root = os.path.abspath(gestion.inbox_root(top))
    if not os.path.isdir(root):
        raise ValueError(f"no existe la carpeta de buzones {root}")
    return root, buzon_propio(root, sesion=sesion)
