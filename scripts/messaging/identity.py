"""ESTRUCTURA-CORTE-INBOX: buzón propio, identidad, relevo y puertos de harness."""
from __future__ import annotations

import datetime
import json
import os
import re
import subprocess
import unicodedata

import roles
from core.records import sesiones  # CORTE-CAPAS-MAILBOX
from messaging.store import mailboxes, named_mailbox

try:
    import gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore


def _superficie():
    """Módulo público (`messaging.mailbox`): los parches por nombre siguen vigentes."""
    from messaging import mailbox
    return mailbox


def buzon_propio(root: str, titulo: str | None = None, sesion: str | None = None,
                 db_path: str | None = None) -> str | None:
    """Buzón propio: AGENT_RELAY_BUZON o el título exacto; con identidad conocida
    el candidato debe estar entre destinatarios/firmantes, sin ella la última
    lectura y luego el título."""
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env:
        return env
    records = sesiones(root) if sesion else None
    if records is not None:
        for pm, entry in records.items():
            if entry["id"] == sesion and not entry.get("creating"):
                return pm
    if sesion:
        try:
            cand, con_identidad = _buzon_por_sesion(root, sesion, db_path)
        except Exception:
            cand, con_identidad = None, False
        if cand:
            return None if records is not None and roles.es_buzon_gestionado(cand) else cand
        if con_identidad:
            return None
    titulo = (titulo or "").strip()
    if records is not None and roles.es_buzon_gestionado(plain(titulo)):
        return None
    return titulo if titulo in _superficie().mailboxes(root) else None


def identidad(cwd: str, sesion: str | None = None) -> tuple[str, str | None]:
    """(carpeta de buzones, buzón propio) de una sesión que vive en `cwd`.

    IDENTIDAD-POR-REGISTRO: el único punto que lo resuelve (`relay quien`, el
    hook y el plugin lo usan). Sin gestión es un ValueError, nunca una ruta inventada.
    """
    r = subprocess.run(["git", "rev-parse", "--show-toplevel"], cwd=cwd,
                       capture_output=True, text=True)
    top = r.stdout.strip()
    if r.returncode != 0 or not top or not gestion:
        raise ValueError(f"{cwd} no está en un repositorio con gestión")
    root = os.path.abspath(gestion.inbox_root(top))
    if not os.path.isdir(root):
        raise ValueError(f"no existe la carpeta de buzones {root}")
    return root, buzon_propio(root, sesion=sesion)


_TITULO_PM = re.compile(r"^\s*(PO|PM-[\w.-]+)")


def _titulo_sesion(root: str, sesion: str, db_path: str | None = None) -> str | None:
    """El buzón que la sesión reclama por su título, o None.

    Solo cuenta si nombra un buzón gestionado (`PM-*`, `PO`).
    """
    titulo = None
    for s in _superficie()._sesiones_puerto(root):
        if s.get("id") == sesion:
            titulo = s.get("titulo")
            break
    if not titulo:
        return None
    m = _TITULO_PM.match(str(titulo))
    if not m:
        return None
    buzon = plain(m.group(1))
    return buzon if roles.es_buzon_gestionado(buzon) else None


def relevo_estado(root: str, sesion: str, db_path: str | None = None) -> tuple[str, str | None, str | None]:
    """(estado, buzon, vigente): `vigente`, `relevada` (otra sesión en su buzón)
    o `ajena`. El reclamo sale de `AGENT_RELAY_BUZON`, el título o la última
    lectura; el registro decide. Sin base o con falla, `ajena`."""
    sesion = (sesion or "").strip()
    if not sesion:
        return ("ajena", None, None)
    try:
        records = sesiones(root)
    except Exception:
        return ("ajena", None, None)
    for pm, entry in records.items():
        if isinstance(entry, dict) and entry.get("id") == sesion and not entry.get("creating"):
            return ("vigente", pm, sesion)
    reclamos: list[str] = []
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env and roles.es_buzon_gestionado(plain(env)):
        reclamos.append(plain(env))
    try:
        titulo = _titulo_sesion(root, sesion, db_path)
    except Exception:
        titulo = None
    if titulo and titulo not in reclamos:
        reclamos.append(titulo)
    try:
        leido, _ = _buzon_por_sesion(root, sesion, db_path)
    except Exception:
        leido = None
    if leido and roles.es_buzon_gestionado(plain(leido)) and plain(leido) not in reclamos:
        reclamos.append(plain(leido))
    for buzon in reclamos:
        entry = records.get(buzon)
        if not isinstance(entry, dict):
            continue
        vigente = entry.get("id")
        if not vigente or entry.get("creating"):
            continue
        if vigente == sesion:
            return ("vigente", buzon, vigente)
        return ("relevada", buzon, vigente)
    return ("ajena", None, None)


def commands(data: str) -> list[str]:
    """Los comandos shell que corrió un mensaje guardado: solo la entrada, nunca la salida."""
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


def plain(name: str) -> str:
    """`PM-auditoría` y `PM-auditoria` son el mismo buzón: los prompts traen tilde, los archivos no."""
    return "".join(c for c in unicodedata.normalize("NFD", name) if unicodedata.category(c) != "Mn")


# --- Puerto de harness: descubre adapters por datos, no por nombre escrito.
# Ante error de un puerto se sigue: el diagnóstico nunca rompe el buzón.
_PUERTOS: list | None = None


def _puertos() -> list:
    global _PUERTOS
    if _PUERTOS is None:
        import harness as puerto
        base = puerto._dir_adapters()
        cargados = []
        for nombre in puerto.registrados(base):
            try:
                cargados.append(puerto.cargar(base, nombre))
            except Exception:
                continue
        _PUERTOS = cargados
    return list(_PUERTOS)


def _sesiones_puerto(root: str) -> list[dict]:
    sesiones: list[dict] = []
    for mod in _superficie()._puertos():
        try:
            sesiones.extend(mod.crear(root).sesiones(root) or [])
        except Exception:
            continue
    return sesiones


def _turno_puerto(root: str, sid: str) -> dict:
    for mod in _superficie()._puertos():
        try:
            turno = mod.crear(root).ultimo_turno(sid)
        except Exception:
            continue
        if isinstance(turno, dict):
            return turno
    return {}


def _estado_puerto(root: str, sid: str) -> str | None:
    for mod in _superficie()._puertos():
        try:
            est = mod.crear(root).estado(sid)
        except Exception:
            continue
        if isinstance(est, dict) and est.get("estado") in ("ocupada", "inactiva", "muerta"):
            return est["estado"]
    return None


def _ms_de(valor) -> float | None:
    """Cuando del puerto (ISO o ms) a ms desde época; None si no se lee."""
    if isinstance(valor, (int, float)) and not isinstance(valor, bool):
        return float(valor)
    if not isinstance(valor, str) or not valor:
        return None
    try:
        return datetime.datetime.fromisoformat(valor.replace("Z", "+00:00")).timestamp() * 1000
    except ValueError:
        return None


def texto_usuario(fila) -> str:
    """El texto que la persona escribió, en la forma neutral que entrega el puerto."""
    try:
        datos = json.loads(fila[0]) if fila else {}
    except (ValueError, TypeError):
        return fila[0] if fila else ""
    if not isinstance(datos, dict):
        return ""
    partes = datos.get("content") if isinstance(datos.get("content"), list) else []
    return datos.get("text") or "".join(c.get("text", "") for c in partes if isinstance(c, dict))


def destinatario_de(prompt: str) -> str | None:
    """Identidad explícita en el primer prompt: TO: <buzón> o Eres PM-<línea>."""
    token = r"[\w-]+(?:\.[\w-]+)*"
    m = (re.match(r"[\s\"'`]*TO:\s*(" + token + r")", prompt or "")
         or re.match(r"[\s\"'`]*[Ee]res\s+(?:(?:el|la)\s+)?((?:PM|Director)-" + token + r"|PO)(?![\w-]|\.[\w-])", prompt or ""))
    return plain(m.group(1)) if m else None


def firmantes_de(turno: dict) -> set[str]:
    """Nombres con que la sesión firma sus envíos, según lo que el puerto observó."""
    firma = re.compile(r"inbox\.py\s+send\b[^\n;&|]*?--from[=\s]+[\"']?([\w.-]+)")
    out = set()
    for valor in (turno.get("firmantes") or []):
        out.update(plain(n) for n in firma.findall(valor)) if "--from" in valor \
            else out.add(plain(valor))
    return out


_READ = re.compile(r"inbox\.py\s+read\s+(?P<root>\"[^\"]+\"|'[^']+'|\S+)\s+(?P<pm>[\w.-]+)(?![\w.-])")


def _buzon_por_sesion(root: str, sesion: str, db_path: str | None = None) -> tuple[str | None, bool]:
    """(último buzón propio leído, identidad conocida) desde `ultimo_turno` del
    puerto; una lectura de revisión no cuenta si hay identidad. Sin puerto,
    (None, False)."""
    sesion = (sesion or "").strip()
    if not sesion:
        return None, False
    turno = _superficie()._turno_puerto(root, sesion)
    if not turno:
        return None, False
    a = destinatario_de(turno.get("primer_prompt") or turno.get("prompt") or "")
    permitidos = ({a} if a else set()) | firmantes_de(turno)
    real = os.path.realpath(root)
    cajas = set(_superficie().mailboxes(root))
    cwd = turno.get("directorio") or ""
    for s in _superficie()._sesiones_puerto(root):
        if s.get("id") == sesion and s.get("directorio"):
            cwd = s["directorio"]
            break
    for cmd in reversed(turno.get("shell") or []):
        if not isinstance(cmd, str):
            continue
        m = _READ.search(cmd)
        if not m:
            continue
        pm = plain(m.group("pm"))
        if pm not in cajas:
            continue
        if permitidos and pm not in permitidos:
            continue  # leyó un buzón ajeno para revisarlo: no es el suyo
        path = os.path.join(cwd or "", os.path.expanduser(m.group("root").strip("'\"")))
        if real == os.path.realpath(path):
            return pm, bool(permitidos)
        named = named_mailbox(path)
        if named and real == os.path.realpath(named):
            return pm, bool(permitidos)
    return None, bool(permitidos)
