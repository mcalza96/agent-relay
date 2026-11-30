#!/usr/bin/env python3
"""One mailbox per PM so they can tell each other what they need to know (references/inbox.md).
Each inbox/<PM>.md is one row per message; the last cell is `unread` until `ack`. `pending` is injected in
PM turns, `check` flags unread mail and runs the diagnostic; see --help for send/read/ack/hook/lanzar. Exit: 0
ok, 1 flagged, 2 usage error.
"""
from __future__ import annotations

from core import main as refmain, paths as _paths, reposo
import argparse
import contextlib
import datetime
import fcntl
import glob
import json
import os
import re
import sys
import subprocess
import unicodedata
from contextlib import closing, contextmanager
from dataclasses import dataclass

import gate_cola, proyectos, roles, destino_valido
from messaging import unregistered, reposo_macos  # CORTE-CAPAS-CORE / RELOJ-SIN-REPOSO R3: adaptador del sistema fuera del núcleo
from core.records import sesiones  # CORTE-CAPAS-MAILBOX: registro de sesiones en capa 0
from core.lecturas import alarma_servicio, items_nuevos, procesos_en_worktree  # CORTE-CAPAS-MAILBOX
import ruteo
import umbrales
import al_dueno
from dw.congela import exigir_descongelado
from core.records import FINAL, LANZAR_DIR, launch_records, line as leer_linea, recibos as leer_recibos  # CORTE-CAPAS-MAILBOX
from dw.transicion import launch_lock_unico as launch_lock
from dw.lineas import quieto_en_linea
from core.paths import queue_dir  # COLA-RUTA-EN-CORE: la ruta de la cola es capa 0
# Elegibilidad en un solo lugar (CUPO-OCIOSO R4). El tope único lo lee
# lanzables de wake_nucleo.MAX_GLOBAL; CUPO_TOPE_DEV se borró de aquí y de allí.
from lanzables import (_archivos_ticket, _deps_fila, _entregas_abiertas,
                       _lanzables_y_oportunidades_datos, _linea_ticket, exigir_sesion_pm, lanzables)
try:
    import gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore

HEADER = """# Inbox of {pm}

Messages to {pm}. Read the unread ones, act, then `inbox.py ack`. Never edit other rows.

| Id | From | Sent | Message | Read |
|---|---|---|---|---|
"""
NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
ROW = re.compile(r"^\|\s*(M-\d+)\s*\|(.*)\|\s*$")
CELL = re.compile(r"(?<!\\)\|")  # a message may hold escaped pipes
FMT = "%Y-%m-%d %H:%M %z"
AVISO_IMPERATIVOS = ("haz", "avanza", "pide", "corrige", "lanza", "revisa", "cierra")
DECISION_RE = re.compile(r"\[decisi[oó]n-due[ñn]o\]", re.IGNORECASE)
BLOQUEO_RE = re.compile(r"\[bloqueo\]", re.IGNORECASE)
# R5 (M-679): remitentes del sistema; sus [bloqueo] no escalan la escalada.
# SISTEMA-SIN-RESPUESTA: única lista; todo literal de `send` debe estar aquí
# (candado en tests/test_sistema_sin_respuesta.py).
SISTEMA = frozenset({"check", "wake", "barrido", "lanzador", "registrar-pr",
                     "vigilante", "gate-cola", "mergear", "aprobar",
                     "dev_worktree", "pr-watch", "motor", "main-rojo"})
ETIQUETAS = frozenset("encargo|decisión-dueño|decisión|decision|al-dueño|aviso|bloqueo|reporte|listo|técnica|aceptación|respuesta|oportunidades".split("|")); ETIQUETA_RE = re.compile(r"^\[([^\]]+)\](?:\s|$)")
# DESPERTAR-CON-MENSAJES: una clasificación, junto a ETIQUETAS; fail-closed.
DESPIERTAN = frozenset("encargo|decisión-dueño|al-dueño|bloqueo|listo|técnica|aceptación|oportunidades".split("|"))
INFORMATIVAS = frozenset("aviso|respuesta|reporte".split("|"))


def despierta(texto: str, sender: str = "", clase: str | None = None) -> bool:
    """SISTEMA: modo de la clase; humanos y PO: la etiqueta de siempre."""
    if sender in SISTEMA: return ruteo.despierta_por_modo(clase or ruteo.clase_de(texto))
    et = (m.group(1).lower() if (m := ETIQUETA_RE.match(texto or "")) else "")
    return et in DESPIERTAN or et not in INFORMATIVAS or bool(_aviso_imperativo(texto))


def aviso_no_respuesta(root: str, sender: str) -> str:
    """Sufijo único de los mensajes de sistema: dice a quién consultar.

    `read`, `pending` y el hook lo comparten; ningún `send` lo arma. El PO
    se resuelve al leer, no al importar, para que rija la configuración
    vigente del proyecto (test_roles_al_llamar).
    """
    return (f" (sistema: no se responde; consultas a {roles.po(root)})"
            if sender in SISTEMA else "")


@dataclass
class Message:
    id: str
    sender: str
    sent: str
    text: str
    read: str
    ack_by: str = ""  # huella del actor (M-1838); celda opcional, ausente en filas viejas

    @property
    def unread(self) -> bool:
        return self.read == "unread"

    def row(self) -> str:
        base = f"| {self.id} | {self.sender} | {self.sent} | {self.text} | {self.read}"
        return base + (f" | {self.ack_by}" if self.ack_by else "") + " |"

def now() -> str:
    return datetime.datetime.now().astimezone().strftime(FMT)

def path_of(root: str, pm: str) -> str:
    if not NAME.match(pm): raise ValueError(f"bad mailbox name {pm!r}: use the PM's name, e.g. PM-ui")
    import roles  # PO-ALIAS: «PO» es el rol, no un buzón; lo ocupa quien diga la configuración
    return os.path.join(root, f"{roles.po(root) if pm == roles.PO_POR_DEFECTO else pm}.md")

def parse(text: str) -> list[Message]:
    found = []
    for line in text.splitlines():
        m = ROW.match(line)
        if m:
            cells = [c.strip() for c in CELL.split(m.group(2))]
            if len(cells) in (4, 5):  # 5 = fila con huella de ack; 4 = formato histórico
                found.append(Message(m.group(1), *cells))
    return found


def messages(root: str, pm: str) -> list[Message]:
    try:
        with open(path_of(root, pm), encoding="utf-8") as f:
            return parse(f.read())
    except FileNotFoundError:
        return []


def mailboxes(root: str) -> list[str]:
    return sorted(os.path.basename(p)[:-3] for p in glob.glob(os.path.join(root, "*.md")))


def _aviso_imperativo(text: str) -> str | None:
    """Si text es [aviso] y trae imperativo en las primeras palabras, retorna el verbo."""
    m = re.match(r"\s*\[aviso\]\s*(.*)", text, re.IGNORECASE)
    if not m:
        return None
    resto = m.group(1).strip()
    if not resto:
        return None
    palabras = re.split(r"\s+", resto)[:4]
    for p in palabras:
        limpio = re.sub(r"[^a-záéíóúñ]", "", p.lower())
        if limpio in AVISO_IMPERATIVOS:
            return limpio
    return None


ARCHIVED = re.compile(r"^(?P<pm>.+)-(?:\d{4}-\d{2}|rescate-\d{4}-\d{2}-\d{2})\.md$")


def _archived_max(root: str, pm: str) -> int:
    """Máximo id archivado del buzón: archivar mueve filas leídas (M-192)."""
    top = 0
    for path in glob.glob(os.path.join(root, "archivo", "*.md")):
        m = ARCHIVED.match(os.path.basename(path))
        if m and m.group("pm") == pm:
            with open(path, encoding="utf-8") as f:
                top = max([top] + [int(x.id[2:]) for x in parse(f.read())])
    return top


def mailbox_arg(arg: str, create: bool = False) -> str:
    """The mailbox for a CLI argument: the repo (its .scrum.toml names it) or the folder.

    A wrong path must fail, never read as an empty mailbox (2026-11-05).
    """
    arg = os.path.abspath(arg)
    if gestion and os.path.exists(os.path.join(arg, ".git")):
        arg = os.path.abspath(gestion.inbox_root(arg))
    if not create and not os.path.isdir(arg):
        raise FileNotFoundError(f"no existe el buzón {arg}")
    return arg


def ensure_mailbox(folder: str) -> None:
    """Create a missing folder only if its repo's .scrum.toml names it.

    A stale path would recreate an orphan mailbox nobody reads (2026-11-05).
    """
    folder = os.path.abspath(folder)
    if os.path.isdir(folder):
        return
    named = named_mailbox(folder)
    if named and named != folder:
        raise FileNotFoundError(f"no existe el buzón {folder}; el de su repo es {named}")
    os.makedirs(folder, exist_ok=True)


def pause(root: str) -> dict | None:
    """The pause in force, or None: `inbox/.pausa` = `<owner PM> <ticket> [why]`.

    Only the owner's devs/nudges run; the sweep keeps running to notice the owner stopped.
    """
    try:
        with open(os.path.join(root, ".pausa"), encoding="utf-8") as f:
            words = (f.readline().split() + [None, None])[:2]
    except FileNotFoundError:
        return None
    owner = words[0] if words[0] and words[0].startswith("PM") else None
    return {"owner": owner, "ticket": words[1] if owner else None}


def named_mailbox(path: str) -> str | None:
    """The mailbox named by the .scrum.toml of the repo holding path, even if gone.

    None outside a repo or without gestion.py.
    """
    repo = os.path.abspath(path)
    while not os.path.isdir(repo):
        repo = os.path.dirname(repo)
    while repo != os.path.dirname(repo) and not os.path.exists(os.path.join(repo, ".git")):
        repo = os.path.dirname(repo)
    if not gestion or not os.path.exists(os.path.join(repo, ".git")):
        return None
    return os.path.abspath(gestion.inbox_root(repo))


def _locked_update(path: str, change) -> str:
    """Apply change(text) -> (new_text, result) under an exclusive lock: PMs write concurrently."""
    ensure_mailbox(os.path.dirname(path) or ".")
    with open(path, "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        new, result = change(f.read())
        f.seek(0)
        f.truncate()
        f.write(new)
        return result


def send(root: str, to: str, sender: str, text: str, when: str | None = None,
         clase: str | None = None) -> str:
    # RUTEO-POR-CLASE: un emisor de sistema sin clase no tiene destino declarado.
    clase = clase or ruteo.clase_de(text)
    if sender in SISTEMA and clase is None:
        raise ValueError(f"remitente de sistema {sender!r} requiere clase de ruteo; usa ruteo.enviar")
    if clase is not None:
        ruteo.validar_clase(clase)
    ruteo.validar_entrada(root, to, sender, text)  # PM → po: solo lo que pide
    destino_valido.validar(root, to)  # antes de crear el archivo
    text = " ".join(text.split()).replace("|", "\\|")
    if not text:
        raise ValueError("empty message")
    if not (etiqueta := ETIQUETA_RE.match(text)) or etiqueta.group(1) not in ETIQUETAS: raise ValueError("message must start with an allowed label")
    if not NAME.match(sender):
        raise ValueError(f"bad sender {sender!r}")
    adv = _aviso_imperativo(text)
    if adv:
        print(f"advertencia: [aviso] con imperativo '{adv}' — si pide hacer algo usa [encargo] (references/inbox.md)", file=sys.stderr)

    def change(old: str):
        old = old or HEADER.format(pm=to)
        seq = path_of(root, to) + ".seq"
        try:
            with open(seq, encoding="utf-8") as f: n = int(f.read())
        except (OSError, ValueError): n = 0
        n = max([n] + [int(m.id[2:]) for m in parse(old)] + [_archived_max(root, to)])
        mid = f"M-{n + 1}"
        with open(seq, "w", encoding="utf-8") as f: f.write(str(n + 1))
        row = Message(mid, sender, when or now(), text, "unread").row()
        return old.rstrip("\n") + "\n" + row + "\n", mid

    mid = _locked_update(path_of(root, to), change)
    # Solo lo que pide acción despierta; aviso_wake lleva los informativos después.
    if despierta(text, sender, clase):
        proyectos.suelto("despertar", root, to)  # DESPERTAR-POR-EVENTO: sin esperar a nadie
    # ASISTENTE-DUENO: [decisión-dueño] y [al-dueño] llegan SIEMPRE al asistente.
    asis = al_dueno.asistente(root)
    if (DECISION_RE.search(text) or al_dueno.AL_DUENO_RE.search(text)) and to != asis and sender != asis:
        send(root, asis, sender, text, when)
    return mid


def ack(root: str, pm: str, ids: list[str], when=None, actor="") -> list[str]:
    """Mark ids read; returns only the ids this mailbox never had. Idempotent: an id already read,
    here or archived (archivar only moves read rows), keeps its first stamp and is not an error."""
    stamp = when or now()
    archived = _archived_max(root, pm)

    def change(old: str):
        vistos, out = set(), []
        for line in old.splitlines():
            m = ROW.match(line)
            if m and m.group(1) in ids:
                msgs = parse(line)
                if not msgs:
                    print(f"aviso: fila {m.group(1)} no parseada, se salta", file=sys.stderr)
                else:
                    msg = msgs[0]
                    vistos.add(msg.id)
                    if msg.unread:
                        msg.read, msg.ack_by = stamp, actor
                        line = msg.row()
            out.append(line)
        return "\n".join(out) + "\n", sorted(i for i in ids if i not in vistos
                                               and not (i[2:].isdigit() and int(i[2:]) <= archived))

    path = path_of(root, pm)
    if not os.path.exists(path):
        return sorted(ids)
    return _locked_update(path, change)


def ack_propio(root, pm, ids, when=None, sesion=None) -> list[str]:
    """M-1838: fail-closed con buzon_propio (env o sesión del registro), sin otra identidad."""
    propio = buzon_propio(root, sesion=sesion)
    if not propio or plain(propio) != plain(pm):
        raise ValueError(f"ack del buzón {pm} rechazado para el actor {propio or sesion or 'sin identidad'}: no es su dueño")
    reg = sesiones(root).get(propio) or {}
    huella = f"buzon={propio} pid={os.getpid()} ses={sesion or reg.get('id') or '-'} harness={reg.get('harness') or '-'}"
    return ack(root, pm, ids, when, actor=huella.replace("|", "/"))


def _linea_mensaje(m: Message, root: str) -> str:
    """La misma línea para `read` y para el aviso: un solo formato."""
    return (f"{m.id} · from {m.sender} · {m.sent}\n  "
            f"{m.text.replace(chr(92) + '|', '|')}{aviso_no_respuesta(root, m.sender)}")


def read(root: str, pm: str, todos: bool = False) -> str:
    vivos = messages(root, pm)
    mostrados = vivos if todos else [m for m in vivos if m.unread]
    if not mostrados:
        return f"{pm}: no unread messages." if not todos else f"{pm}: no messages."
    lines = [_linea_mensaje(m, root) for m in mostrados]
    ids = " ".join(m.id for m in mostrados)
    return "\n".join(lines) + f"\nAfter acting on them: inbox.py ack {root} {pm} {ids}"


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
    return titulo if titulo in mailboxes(root) else None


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
    for s in _sesiones_puerto(root):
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
    for mod in _puertos():
        try:
            sesiones.extend(mod.crear(root).sesiones(root) or [])
        except Exception:
            continue
    return sesiones


def _turno_puerto(root: str, sid: str) -> dict:
    for mod in _puertos():
        try:
            turno = mod.crear(root).ultimo_turno(sid)
        except Exception:
            continue
        if isinstance(turno, dict):
            return turno
    return {}


def _estado_puerto(root: str, sid: str) -> str | None:
    for mod in _puertos():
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
    turno = _turno_puerto(root, sesion)
    if not turno:
        return None, False
    a = destinatario_de(turno.get("primer_prompt") or turno.get("prompt") or "")
    permitidos = ({a} if a else set()) | firmantes_de(turno)
    real = os.path.realpath(root)
    cajas = set(mailboxes(root))
    cwd = turno.get("directorio") or ""
    for s in _sesiones_puerto(root):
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


def pending(root: str, buzon: str | None = None, sesion: str | None = None) -> str:
    """Línea del hook (implementación en `despertar.py`, su núcleo)."""
    import despertar  # diferido: despertar importa inbox
    return despertar.texto_pending(root, buzon, sesion)


def age_hours(sent: str, today: datetime.datetime) -> float | None:
    try:
        return (today - datetime.datetime.strptime(sent, FMT)).total_seconds() / 3600
    except ValueError:
        return None


def _infer_expected(ticket: str, prompt: str) -> str | None:
    """artefacto esperado (reporte/ruta) inferido del ticket/prompt, sin bloquear."""
    if not ticket or ticket == "CAL-?":
        return None
    try:
        pp = os.path.abspath(prompt) if prompt else ""
        m = re.search(r"/(epic-[^/]+)/", pp)
        return os.path.join(m.group(1), "reports", f"{ticket}.md") if m else None
    except Exception:
        return None


def write_request(path: str, data: dict) -> None:
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump({k: v for k, v in data.items() if not k.startswith("_")}, f, ensure_ascii=False)
    os.replace(tmp, path)


def devs_procesados(root: str) -> set[str]:
    """Devs que reap_finished ya procesó (el `.aviso-dev` de la cola): el registro que evita avisar
    dos veces y el único que autoriza borrar su sesión, así que también dice que ya no corren."""
    try:
        with open(os.path.join(queue_dir(root), ".aviso-dev"), encoding="utf-8") as f:
            return {line.strip() for line in f if line.strip()}
    except FileNotFoundError:
        return set()


def status_recibo(root: str, pedido_id: str) -> str | None:
    """`status` del recibo; None sin recibo legible (lector único)."""
    return next((d.get("status") for pid, d, _ in leer_recibos(root) if pid == pedido_id), None)


def pedido_abierto(root: str, ticket: str, *, retry: bool = False,
                   registros: list[dict] | None = None) -> str | None:
    """Id del primer pedido abierto de `ticket` (chokepoint); lo decide el motor.

    La cola sigue siendo del writer de `inbox`; el estado de cada candidato lo
    deriva `dw.estado`, igual que los otros lectores. `--retry` ignora un recibo
    no final, como siempre. `registros` es la lectura ya hecha del log.
    """
    from dw import estado as motor  # perezoso: dw.estado no importa inbox al cargar
    qdir = queue_dir(root)
    for patron in ("*.json", "*.json.claim", "*.json.blocked"):
        for p in sorted(glob.glob(os.path.join(qdir, patron))):
            try:
                with open(p, encoding="utf-8") as f:
                    datos = json.load(f)
            except (OSError, ValueError):
                continue
            if datos.get("ticket") == ticket:
                pid = datos.get("id") or os.path.basename(p).split(".json")[0]
                if motor.abierto(motor.estado(root, datos), retry=retry):
                    return pid
    for e in registros if registros is not None else launch_records(root):
        if e.get("ticket") != ticket:
            continue
        pid = e.get("id")
        if motor.abierto(motor.estado(root, e), retry=retry):
            return pid
    return None


def _review_pending(root: str, entry: dict, db_path: str | None = None) -> bool:
    """Una entrega o un turno exitoso requiere devolución explícita del PM."""
    expected = entry.get("expected")
    if expected:
        report = os.path.join(os.path.dirname(os.path.abspath(root)), expected)
        since = datetime.datetime.fromisoformat(entry["ts"]).timestamp()
        if os.path.isfile(report) and os.path.getmtime(report) >= since:
            return True
    sid = entry.get("session")
    if sid and _estado_puerto(root, sid) not in (None, "ocupada"):
        return _turno_puerto(root, sid).get("outcome") == "succeeded"
    return False


def read_dev_prompt(path: str, ticket: str) -> str:
    """El prompt del dev; si no abre con `TO:`, se lo pone el lanzador desde el ticket
    (`TO: dev-<ticket>`, la convención de los prompts reales) en vez de rechazarlo."""
    with open(path, encoding="utf-8-sig") as file:
        text = file.read()
    if re.fullmatch(r"TO:[ \t]+\S.*", text.partition("\n")[0]):
        return text
    return f"TO: dev-{ticket}\n\n{text}"


def lanzar(root: str, pm: str, ticket: str, prompt: str, sender: str | None = None, *, retry: bool = False, project: str | None = None, linea: str | None = None, harness: str | None = None) -> str:
    """Encola un pedido en la cola de `inbox`. Vuelve al instante con el id del pedido."""
    sender = sender or pm
    if not NAME.match(pm):
        raise ValueError(f"bad pm {pm!r}")
    if not re.match(r"^[A-Za-z0-9._-]+$", ticket):
        raise ValueError(f"bad ticket {ticket!r}")
    prompt = os.path.abspath(os.path.expanduser(prompt))
    if not os.path.isfile(prompt):
        raise ValueError(f"prompt not found: {prompt}")
    if harness is not None:  # misma regla del despacho: ruta o nombre sin adapter se rechazan al encolar
        import harness as _puerto
        try: _puerto.cargar(_puerto._dir_adapters(), harness)
        except (ValueError, LookupError) as exc: raise ValueError(f"harness invalido {harness!r}: usa el nombre de un adapter registrado o nada para el del servicio ({exc})") from exc
    # Solo la cola del buzón se observa; la primitiva decide cuál es (2026-11-04).
    buzon = gestion.buzon(root) if gestion else os.path.realpath(root)
    if buzon != os.path.realpath(root):
        raise ValueError(f"{root} es el proyecto, no el buzón; ¿quisiste decir {buzon}?")
    if not os.path.isdir(root):
        raise ValueError(f"no existe el buzón {root}")
    origen = "resuelto desde --repo" if project is not None else "resuelto desde el cwd (sin --repo)"
    if project is None:
        result = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True)
        project = result.stdout.strip() if result.returncode == 0 else ""
    project = os.path.realpath(project) if project else ""
    if proyectos.es_copia_de_skill(project):
        raise ValueError(proyectos.texto_no_aplicacion(project, origen))
    if not project or not gestion or os.path.realpath(gestion.inbox_root(project)) != os.path.realpath(root):
        raise ValueError("indica --repo con el repositorio de aplicación cuyo .scrum.toml apunta a este buzón")
    linea = linea or _linea_ticket(_gestion_de(root) or "", ticket)
    if not linea:
        exigir_sesion_pm(root, pm, project)  # antes lo exigía `pm_line` → `open_line`
    if linea:
        ln = leer_linea(root, linea)
        if ln["pm"] != pm or os.path.realpath(ln["project"]) != project:
            raise ValueError(f"la línea {linea} es de {ln['pm']} en {ln['project']}")
    qdir = queue_dir(root)
    os.makedirs(qdir, exist_ok=True)
    # Un ticket no se encola dos veces: un solo predicado decide el pedido abierto.
    with launch_lock(root):
        abierto = pedido_abierto(root, ticket, retry=retry)
        if abierto:
            # Solo nombra al pedido que frena; las frases históricas se conservan
            # en el mensaje. La decisión ya la tomó `pedido_abierto`.
            sid = next((e.get("session") for e in launch_records(root)
                        if e.get("id") == abierto), None)
            estado = _estado_puerto(root, sid) if sid else None
            detalle = (f" con dev vivo {sid}" if estado == "ocupada"
                       else " no observable" if estado in (None, "muerta") else "")
            raise ValueError(f"en cola, no reintentes, mira inbox/{LANZAR_DIR}/log "
                             f"(ticket {ticket} abierto: {abierto}{detalle})")
        records = launch_records(root)
        previous = [e for e in records if e.get("ticket") == ticket
                    and status_recibo(root, e.get("id") or "") not in FINAL]
        if previous and not retry and _review_pending(root, previous[-1]):
            raise ValueError(f"{ticket} tiene una entrega pendiente de revisión; solo una devolución explícita del PM permite --retry")
        exigir_descongelado(root, project, ticket, _archivos_ticket, gestion)
        stamp = datetime.datetime.now().astimezone().strftime("%Y%m%d%H%M%S")
        uniq = f"{ticket}--{pm}--{stamp}-{os.getpid()}"
        path = os.path.join(qdir, f"{uniq}.json")
        counter = 0
        known_ids = {e.get("id") for e in records}
        while os.path.exists(path) or os.path.basename(path)[:-5] in known_ids:
            counter += 1
            path = os.path.join(qdir, f"{uniq}-{counter}.json")
        uniq = os.path.basename(path)[:-5]
        expected = _infer_expected(ticket, prompt)
        data = {"id": uniq, "pm": pm, "ticket": ticket, "prompt": prompt, "from": sender,
                "created": now(), "status": "pending", "retry": retry, "project": project, "harness": harness}
        if expected:
            data["expected"] = expected
        if linea:
            data["linea"] = linea
        write_request(path, data)
    # SUPERSEDE-AL-ENTREGAR: el relanzamiento no toca la entrega anterior ni
    # le abre recibo propio; lo materializa entregar.
    if not retry:
        from dw.transicion import transicionar
        transicionar(root, uniq, "encolado", **{k: v for k, v in data.items() if k not in ("id", "status")})
    return uniq


# --- EJEC-DP: diagnostico de PM parado + vigilancia, todo en `check` (sin comando nuevo) ---
#
# Umbrales en UN solo lugar: scripts/umbrales.py (UMBRALES-UNICO, claves dp_*).
# Se leen con umbrales.leer(root) en cada llamada; sin dict propio aqui.
ESTADO_CHECK = ".check-estado.json"  # registro de enviados (sin duplicar nivel)
TICKET_RE = re.compile(r"([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)")


def _dev_buzon_vivo(root: str, buzon: str) -> bool:
    """Pedido vigente con sesión activa para este buzón, según `sesiones`/`estado` del puerto."""
    import archivar  # primitiva de archivado existente
    try:
        if os.path.getsize(os.path.join(root, ".wakes.log")) > 256 * 1024:  # como `tick.log`
            archivar.wakes(root, datetime.datetime.now().astimezone(), False)
    except OSError:
        pass
    terminales = FINAL | {"finished", "verified"}  # legados sin recibo real
    procesados = devs_procesados(root)
    sesiones = _sesiones_puerto(root)
    for pedido in launch_records(root):
        sid = pedido.get("session")
        if not sid or sid in procesados or pedido.get("status") in terminales:
            continue
        if _estado_puerto(root, sid) != "ocupada":
            continue
        s = next((s for s in sesiones if s.get("id") == sid), {})
        destino = s.get("buzon")
        if destino in (None, "dev") and pedido.get("ticket"):
            destino = f"dev-{pedido['ticket']}"
        if destino != buzon:
            continue
        if pedido.get("id") and status_recibo(root, pedido["id"]) in terminales:
            continue
        return True
    return False


def _lineas_wakes(root: str, corte: datetime.datetime | None = None) -> list[tuple[str, str, bool, list[str]]]:
    """(cruda, pm, woke, ids) de `.wakes.log`; con corte, solo lee el final."""
    try:
        with open(os.path.join(root, ".wakes.log"), "rb") as f:
            if corte is None:
                crudas = f.read().decode("utf-8", "replace").splitlines()
            else:
                pref, tam = corte.strftime("%Y-%m-%d %H:%M"), os.fstat(f.fileno()).st_size
                f.seek(max(0, tam - 65536))
                crudas = f.read().decode("utf-8", "replace").splitlines()
                crudas = crudas[1:] if tam > 65536 else crudas
                crudas = [r for r in crudas if not (r[:4].isdigit() and r[:16] < pref)]
    except OSError:
        return []
    out = []
    for raw in crudas:
        p = raw.split()
        if len(p) >= 4:
            woke = len(p) >= 8 and p[4] == "woke" and p[6] == "for"
            out.append((raw, p[3], woke, p[7:] if woke else []))
    return out


def _sesion_registrada(root: str, pm: str) -> str | None:
    """Id de sesión del buzón en el registro (cualquier harness), o None.

    Sin registro es «sin sesión», no atasco: mide actividad, no vigencia.
    """
    try:
        entrada = sesiones(root).get(pm)
    except Exception:
        return None
    if isinstance(entrada, str):
        return entrada or None
    if isinstance(entrada, dict) and not entrada.get("creating"):
        return entrada.get("id") or None
    return None


def _ultima_actividad(root: str, sid: str | None):
    """Última actividad del puerto en ms desde época, o None sin datos."""
    if not sid:
        return None
    return _ms_de(_turno_puerto(root, sid).get("cuando"))


def _conteo_wakes(root: str, pm: str, ids: list[str],
                  corte: datetime.datetime | None = None,
                  lineas: list | None = None) -> dict[str, int]:
    """Wakes que nombran ese id para ese buzón sin ack (M-598); `lineas` evita releer."""
    lineas = lineas if lineas is not None else _lineas_wakes(root, corte)
    return {mid: sum(1 for _, p, woke, wids in lineas if woke and p == pm and mid in wids)
            for mid in ids}


def _tope_reenvios(root: str) -> float:
    """Tope M-598 desde UMBRALES-UNICO (R4 fix 4): reenvios sin ack antes del
    resumen + ATASCO con sesion activa."""
    return umbrales.leer(root)["dp_tope_reenvios"]


def resumen_wake(root: str, pm: str) -> str | None:
    """Resumen del wake al superar el tope de reenvíos (M-598), o la instrucción
    ASISTENTE-DUENO si el buzón del asistente tiene [al-dueño] sin leer. None si
    no hay nada (el wake entrega el cuerpo normal)."""
    noleidos = [m for m in messages(root, pm) if m.unread]
    if not noleidos:
        return None
    partes = []
    instr = al_dueno.instruccion(root, pm, noleidos)
    if instr:
        partes.append(instr)
    if any(n > _tope_reenvios(root) for n in
           _conteo_wakes(root, pm, [m.id for m in noleidos]).values()):  # M-598
        ids = ", ".join(m.id for m in noleidos)
        partes.append(f"tienes {len(noleidos)} pendientes: {ids}, haz ack")
    return " ".join(partes) if partes else None


def aviso_wake(root: str, pm: str, sid: str | None):
    """Constructor único del aviso (implementado en `despertar.py`, su núcleo)."""
    import despertar  # diferido: despertar importa inbox
    return despertar.aviso_wake(root, pm, sid)


def _despertar_falla(ultimo: str | None) -> bool:
    """La última línea del buzón en `.wakes.log` es un despertar que no entregó."""
    p = (ultimo or "").split()
    return p[4:6] == ["wake", "failed"] or p[4:5] in (["skipped:"], ["busy:"])


def _min_desde(enviado: str, today: datetime.datetime) -> float:
    """Minutos desde el sello `YYYY-MM-DD HH:MM -0300` de un mensaje; 0 si no se lee."""
    try:
        t = datetime.datetime.strptime(enviado.strip(), "%Y-%m-%d %H:%M %z")
    except ValueError:
        return 0.0
    return reposo.minutos_despierto(t, today)


def _diagnostico_buzon(root: str, pm: str, noleidos: list[Message], lineas: list, sid: str | None,
                       today: datetime.datetime, pendientes: list[tuple[str, Message]] | None = None) -> tuple[str, str | None]:
    """(linea, flag de ATASCO o None) del buzon: inactividad + 3 wakes, o
    dp_tope_reenvios wakes (M-598); umbrales de UMBRALES-UNICO. «Bloqueado por»
    = [bloqueo] enviado por el PM y sin responder en cualquier buzón."""
    u = umbrales.leer(root)
    ultimo = next((raw for raw, p, _, _ in reversed(lineas) if p == pm), None)
    conteos = _conteo_wakes(root, pm, [m.id for m in noleidos], lineas=lineas)
    if sid is None:
        sesion_txt, inactiva, mins = "sin sesion registrada", False, None
    else:
        tc = _ultima_actividad(root, sid)
        if tc is None:
            sesion_txt, inactiva, mins = f"sesion {sid}: sin actividad", True, None
        else:
            mins = reposo.minutos_despierto(tc / 1000, today)
            estado = "inactiva" if mins > u["dp_atasco_min"] else "activa"
            sesion_txt = f"sesion {sid}: {estado} hace {mins:.0f} min"
            inactiva = mins > u["dp_atasco_min"]
    if noleidos:
        nl = ", ".join(f"{mid} ({conteos[mid]} wakes)" for mid in conteos)
    else:
        nl = "ninguno"
    if pendientes is None:
        _e = _cargar_estado(root)
        pendientes = _decisiones_pendientes(root, _corte_arranque(_e, today))
        _guardar_estado(root, _e)
    abiertos = sorted(f"{pm2} {m2.id}" for pm2, m2 in pendientes
                      if m2.sender == pm and BLOQUEO_RE.search(m2.text))
    repetidos = [mid for mid, n in conteos.items() if n >= u["dp_atasco_wakes"]]
    topados = [mid for mid, n in conteos.items() if n > u["dp_tope_reenvios"]]
    if abiertos:
        # ESCALA-DUENO R3 (rework claude M-613): el [bloqueo] que el PM ENVIÓ
        # vive en el buzón del PO, no en mensajes propios: PM bloqueado si
        # tiene [bloqueo] enviado y sin responder en CUALQUIER buzón (leído
        # o no; solo la respuesta con cita lo levanta). Uno recibido no exime.
        veredicto, flag = f"bloqueado por {', '.join(abiertos)}", None
    elif topados:
        # M-598: pasado el tope de reenvíos sin ack, ATASCO aunque la sesión
        # esté activa (el wake ya solo entrega resumen).
        detalle = ", ".join(f"{mid} en {conteos[mid]} wakes" for mid in topados)
        veredicto = f"ATASCO (reenvíos sin ack: {detalle}; supera tope {u['dp_tope_reenvios']})"
        flag = f"{pm}: ATASCO reenvíos sin ack ({detalle})"
    elif noleidos and _despertar_falla(ultimo) and _min_desde(noleidos[0].sent, today) > u["dp_atasco_min"]:
        # DESPERTAR-FALLA: 1048 «wake failed» seguidos (23→26-11) con 66 sin leer
        # daban «sin atasco»: un despertar que no entrega no cuenta como wake.
        veredicto = f"ATASCO (el despertar falla: {ultimo})"
        flag = f"{pm}: ATASCO el despertar falla y hay {len(noleidos)} sin leer desde {noleidos[0].sent}"
    elif sid is None:
        veredicto, flag = "sin sesion", None
    elif inactiva and repetidos:
        detalle = ", ".join(f"{mid} en {conteos[mid]} wakes" for mid in repetidos)
        veredicto = f"ATASCO ({sesion_txt}; {detalle})"
        hace = f" hace {mins:.0f} min" if mins is not None else ""
        flag = f"{pm}: ATASCO sesion inactiva{hace} y sin leer repetido ({detalle})"
    else:
        veredicto, flag = "sin atasco", None
    linea = (f"{pm}: ultimo wake: {ultimo or 'sin wakes'}; {sesion_txt}; "
             f"sin leer: {nl}; veredicto: {veredicto}")
    return linea, flag


def _gestion_de(root: str) -> str | None:
    """Carpeta de gestion si la raiz es su inbox (tiene epic-*/STATUS.md al lado)."""
    g = os.path.dirname(os.path.abspath(root))
    import status
    return g if status.hay_status(g) else None


def _sin_barrido(root: str, gestion: str) -> list[str]:
    import proyectos, harness as puerto
    rs = [e["repo"] for e in proyectos.lista() if os.path.realpath(e.get("gestion", "")) == os.path.realpath(gestion)]
    return [f"sin barrido instalado: {r}; corre wake.py --instala-barrido {r}"
            for r in rs if puerto.barrido_instalado(root, r) is False]


def _filas_status(gestion: str, lector=None) -> list[tuple[str, str, list[str]]]:
    """[(epica, ticket, celdas)]; `lector` es el memo del refresco que evita
    reabrir las mismas fuentes por fila al derivar la vida.
    """
    import status  # noqa: E402  (perezoso: se importan entre sí)
    salida = []
    with status.con_ascendientes():  # un solo `gh pr list` por llamada, no por fila
        for ruta, _, celdas in status.filas(gestion):
            if celdas[0].strip().lower() == "ticket":
                continue
            m = TICKET_RE.match(celdas[0].strip())
            if not m: continue
            e = status.estado_de(celdas[3])
            if not status.en_fondo() and e in status.DERIVADOS:
                celdas = list(celdas); celdas[3] = status.estado_derivado(m.group(1), gestion, celda=celdas[3], lector=lector) + celdas[3][len(e):]
            salida.append((os.path.basename(os.path.dirname(ruta)), m.group(1), celdas))
    return salida


def _estado(celdas: list[str]) -> str:
    return celdas[3].strip() if len(celdas) > 3 else ""


def _empieza(estado: str, *prefs: str) -> bool:
    e = estado.strip().lower()
    return any(e.startswith(p) for p in prefs)


def _cargar_estado(root: str) -> dict:
    try:
        with open(os.path.join(root, ESTADO_CHECK), encoding="utf-8") as f:
            datos = json.load(f)
            return datos if isinstance(datos, dict) else {}
    except (OSError, ValueError):
        return {}


def _guardar_estado(root: str, estado: dict) -> None:
    write_request(os.path.join(root, ESTADO_CHECK), estado)


def _vigilancia(root: str, gestion: str, today: datetime.datetime, estado: dict,
                filas: list[tuple[str, str, list[str]]]) -> tuple[list[str], list[str]]:
    """STOP/reported quietos: [bloqueo] al PO y al asistente, solo ítems nuevos."""
    u, asis, buzon_po = umbrales.leer(root), al_dueno.asistente(root), roles.po(root)
    lineas, flags, ahora = [], [], today.timestamp()
    vistos = estado.setdefault("vigilancia", {})
    avisados = estado.setdefault("avisados", {})
    actuales, candidatas_po, candidatas_asis, datos = set(), [], [], {}
    for epic, ticket, celdas in sorted(filas):
        motivo = _estado(celdas)
        if not _empieza(motivo, "stop", "reported"):
            continue
        actuales.add(ticket)
        huella = "|".join(celdas)
        reg = vistos.get(ticket)
        if not isinstance(reg, dict) or reg.get("hash") != huella:
            reg = {"epic": epic, "hash": huella, "visto": ahora, "po": False, "tecnica": False}
            vistos[ticket] = reg
        quieto = reposo.minutos_despierto(reg["visto"], ahora)
        detalle = quieto_en_linea(root, ticket)
        lineas.append(f"vigilancia: {ticket} ({epic}) quieto hace {quieto:.0f} min: {motivo}{detalle}")
        datos[ticket] = (epic, motivo, detalle, quieto)
        if quieto >= u["dp_stop_min"]:
            candidatas_po.append(f"quieto:{ticket}")
        if quieto >= u["dp_po_tecnica_min"]:
            candidatas_asis.append(f"quieto:{ticket}")
    nuevas_po = set(items_nuevos(avisados, f"vigilancia:{buzon_po}", candidatas_po or avisados.get(f"vigilancia:{buzon_po}", [])))
    nuevas_asis = (nuevas_po if asis == buzon_po else
                   set(items_nuevos(avisados, f"vigilancia:{asis}", candidatas_asis or avisados.get(f"vigilancia:{asis}", []))))
    for ticket, (epic, motivo, detalle, quieto) in datos.items():
        clave = f"quieto:{ticket}"
        base = f"[bloqueo] {ticket} ({epic}) quieto hace {quieto:.0f} min"
        texto = f"{base}: {motivo}{detalle} "
        if clave in candidatas_po:
            vistos[ticket]["po"] = True
            if clave in nuevas_po:
                ruteo.enviar(root, "decision", "check", texto + "Revisa su STATUS o reasígnalo.")
                flags.append(f"PO: {base}")
        if clave in candidatas_asis:
            vistos[ticket]["tecnica"] = True
            if asis != buzon_po and clave in nuevas_asis:
                aviso = texto.replace(": ", " (ya avisado al PO): ", 1)
                ruteo.enviar(root, "al-dueno", "check", aviso + "Revisa su STATUS o reasígnalo.")
                flags.append(f"{asis}: {base}")
    for ticket in [t for t in vistos if t not in actuales]:
        del vistos[ticket]
    return lineas, flags


def _devs_corriendo(root: str, db=None) -> dict:
    """pm -> [tickets] con dev vivo: puerto ocupado o proceso en su worktree;
    LINEA-QUIETA-DEV-VIVO: la vida sale de `wake_nucleo`."""
    corriendo: dict = {}
    try:
        registros = launch_records(root)
    except Exception:
        return corriendo
    for e in registros:
        sid = e.get("session")
        directorio = e.get("directory")
        if sid and (_estado_puerto(root, sid) == "ocupada"
                    or (directorio and os.path.isdir(directorio)
                        and procesos_en_worktree(directorio))):
            corriendo.setdefault(e.get("pm") or "?", []).append(e.get("ticket") or "?")
    return corriendo


devs_corriendo = _devs_corriendo  # pública: `sweep` la llama sin nombre privado


def _enjambre(root: str, gestion: str, today: datetime.datetime, db=None, estado=None,
              filas: list[tuple[str, str, list[str]]] | None = None) -> tuple[list[str], list[str]]:
    """Sin dev corriendo + sin actividad PM en 10 min + tickets open/pending en
    algun STATUS -> aviso al PO con minutos y lista; sin repetir.
    Umbral desde UMBRALES-UNICO (umbrales.leer)."""
    u = umbrales.leer(root)
    estado = estado if isinstance(estado, dict) else {}
    filas = filas or []
    sids = []
    try:
        registros = sesiones(root)
    except Exception:
        registros = {}
    for pm in registros:
        if roles.es_buzon_gestionado(pm):
            sid = _sesion_registrada(root, pm)
            if sid:
                sids.append(sid)
    ultima = None
    for sid in sids:
        tc = _ultima_actividad(root, sid)
        if tc is not None and (ultima is None or tc > ultima):
            ultima = tc
    abiertos = sorted({t for _, t, c in filas if _empieza(_estado(c), "open", "pending")})
    corriendo = _devs_corriendo(root)
    if ultima is None:
        return ["enjambre: sin actividad PM registrada, no se evalúa"], []
    quieto = reposo.minutos_despierto(ultima / 1000, today)
    base = (f"enjambre: devs corriendo: {sum(len(v) for v in corriendo.values())}; "
            f"PM quieto hace {quieto:.0f} min; abiertos/pending: "
            f"{', '.join(abiertos) if abiertos else 'ninguno'}")
    enj = estado.setdefault("enjambre", {})
    if not isinstance(enj, dict):
        enj = estado["enjambre"] = {}
    if corriendo or quieto <= u["dp_enjambre_min"] or not abiertos:
        enj.pop("firma", None)
        return [base + "; sin aviso"], []
    firma = "|".join(abiertos)
    if enj.get("firma") == firma:
        return [base + "; ya avisado, no se repite"], []
    ruteo.enviar(root, "decision", "check",
                 f"[bloqueo] enjambre ocioso: sin dev corriendo y sin actividad PM hace {quieto:.0f} min; "
                 f"abiertos/pending: {', '.join(abiertos)}. Revisa las oportunidades o reasigna.")
    enj["firma"] = firma
    return [base + "; avisado al PO"], \
        [f"PO: [bloqueo] enjambre ocioso hace {quieto:.0f} min (abiertos: {', '.join(abiertos)})"]


def _cupo_ocioso(root: str, gestion: str, today: datetime.datetime, estado: dict,
                 lanz: list[dict], filas: list[tuple[str, str, list[str]]]
                 ) -> tuple[list[str], str, str]:
    """Sección de cupo del aviso único (`motivo` None, quietud > umbral): no envía
    mensaje propio, viaja en `[oportunidades]` con firma de tickets estable."""
    u = umbrales.leer(root)
    celdas_por_ticket = {t: c for _, t, c in filas}
    quietos = []
    for item in lanz:
        if item["motivo"] is not None:
            continue
        celdas = celdas_por_ticket.get(item["ticket"])
        mins = _edad_fila(celdas, today) if celdas else None
        if mins is not None and mins > u["cupo_ocioso_min"]:
            quietos.append((item, mins))
    vistos = estado.setdefault("cupo_ocioso", {})
    if not isinstance(vistos, dict):
        vistos = estado["cupo_ocioso"] = {}
    if not quietos:
        vistos.pop("firma", None)
        return [f"cupo ocioso: ninguno > {u['cupo_ocioso_min']} min"], "", ""
    firma = "|".join(item["ticket"] for item, _ in quietos)
    detalle = " · ".join(
        f"{item['ticket']} (PM {item['pm']}, {', '.join(item['files'])}) quieto {mins:.0f} min"
        for item, mins in quietos)
    vistos["firma"] = firma
    return ([f"cupo ocioso: {len(quietos)} lanzables quietos > {u['cupo_ocioso_min']} min: "
             + ", ".join(item["ticket"] for item, _ in quietos)], detalle, firma)


# --- PO-PROACTIVO: `check` avisa al PO cuando cambia (reusa recibos, lineas, vigilancia) ---
OPO_TERMINAL = ("closed", "dropped", "descartado", "fusionado")


def _linea_activa(ln: dict) -> bool:
    """Único predicado: `_linea_en_main` es None ⇒ activa (o duda, fail-closed)."""
    return _linea_en_main(ln.get("project") or "", ln.get("branch") or "",
                          ln.get("base")) is None


def _lineas_abiertas(root: str) -> list[dict]:
    """Líneas activas de `.lineas/*.json`, según su rama contra origin/main."""
    try:
        rutas = sorted(glob.glob(os.path.join(root, ".lineas", "*.json")))
    except OSError:
        return []
    lineas = []
    for path in rutas:
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if isinstance(datos, dict) and datos.get("branch") and _linea_activa(datos):
            lineas.append(datos)
    return lineas


def _pms_libres(root: str, db) -> list[str]:
    """PMs que pueden lanzar: sin tope por PM (CUPO-REAL); solo MAX_GLOBAL.

    Ni PR abierto ni dev corriendo ocupan: se congela la línea, no el trabajo.
    """
    return sorted(pm for pm in mailboxes(root)
                  if pm != roles.po(root) and roles.es_buzon_gestionado(pm))


def _minutos(texto: str, today: datetime.datetime) -> float | None:
    """Minutos entre `today` y el texto (FMT, o solo fecha = medianoche)."""
    try:
        momento = datetime.datetime.strptime(texto.strip(), FMT)
    except ValueError:
        m = re.match(r"(\d{4}-\d{2}-\d{2})", (texto or "").strip())
        if not m:
            return None
        try:
            momento = datetime.datetime.strptime(m.group(1), "%Y-%m-%d")
        except ValueError:
            return None
        momento = momento.replace(tzinfo=today.tzinfo)
    return reposo.minutos_despierto(momento, today)


def _edad_fila(celdas: list[str], today: datetime.datetime) -> float | None:
    """Minutos desde Updated (o la fecha en State) de la fila, o None."""
    actual = celdas[6].strip() if len(celdas) > 6 else ""
    minutos = _minutos(actual, today) if actual else None
    if minutos is None:
        m = re.search(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} [+-]\d{4}", _estado(celdas))
        minutos = _minutos(m.group(0), today) if m else None
    return minutos


def _linea_en_main(project: str, branch: str, base: str | None) -> str | None:
    """SHA de main si el head ya está ahí; None si activo, '' si la rama no existe."""
    if not project or not branch:
        return None
    try:
        rama = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch],
                              capture_output=True, text=True)
        if rama.returncode:
            return ""  # rama retirada: no está activa, aunque quede el registro
        head = rama.stdout.strip()
        if not head:
            return ""
        if base and head == base:
            return None  # recién abierta: activa sin commits propios
        sha_main = refmain.sha(project)
        if not sha_main:
            return None
        viejo = subprocess.run(["git", "-C", project, "merge-base",
                                "--is-ancestor", head, sha_main], capture_output=True)
        return sha_main if viejo.returncode == 0 else None
    except Exception:
        return None


def _orden_drop(gestion: str, t: str) -> str:
    return f"python3 scripts/relay.py status marcar {gestion} {t} dropped --nota <porque>"


def _visto_tecnico(reg: dict) -> bool:
    """Visto del técnico: clave neutral, con la histórica como reserva de lectura."""
    return bool(reg.get("tecnica", reg.get(roles.BUZON_TECNICO_HISTORICO, False)))


def _previo_vigilancia(estado: dict) -> dict:
    """Vigilancia previa: único punto para el cálculo de oportunidades."""
    return {t: (bool(r.get("po")), _visto_tecnico(r))
            for t, r in ((estado.get("vigilancia") or {}).items())
            if isinstance(r, dict)}


def _oportunidades(root: str, gestion: str, today: datetime.datetime, db, estado: dict,
                   filas: list, previo: dict, lanz: list[dict] | None = None,
                   cupo: tuple[str, str] = ("", "")) -> tuple[list[str], list[str]]:
    """Aviso de oportunidades: cálculo compartido y solo lo nuevo por buzón."""
    from pendientes import oportunidades_items, oportunidades_lineas
    items, quietas, flags_q = oportunidades_items(
        root, gestion, today, filas, previo, lanz, _corte_arranque(estado, today), db, estado)
    for texto, clave, pm in quietas:  # el aviso va al PM de la línea, no al PO
        sha = re.search(r"entrega ([0-9a-f]{12}) sin integrar", texto)
        clave += f":{sha.group(1) if sha else 'vacía'}"  # M-775: otra entrega, otro atasco
        if not any(clave in m.text for m in messages(root, pm)):
            ruteo.enviar(root, "tecnico", "check", f"[encargo] {texto} [{clave}]", pm=pm)
    lineas = oportunidades_lineas(items, quietas)
    flags: list[str] = list(flags_q)
    opo = estado.setdefault("oportunidades", {})
    if not isinstance(opo, dict):
        opo = estado["oportunidades"] = {}
    avisados = estado.setdefault("avisados", {})
    if not isinstance(avisados, dict):
        avisados = estado["avisados"] = {}
    buzon_po = roles.po(root)
    claves = [f"opo:{c}" for _, c in items] + ([f"cupo:{cupo[1]}"] if cupo[1] else [])
    nuevas = set(items_nuevos(avisados, f"oportunidades:{buzon_po}", claves))
    nuevos = [(t, e) for t, e in items if f"opo:{e}" in nuevas]
    cupo_nuevo = bool(cupo[1] and f"cupo:{cupo[1]}" in nuevas)
    if nuevos or cupo_nuevo:
        detalle = " · ".join(t for t, _ in nuevos)
        if cupo_nuevo:
            detalle += (" · " if detalle else "") + f"cupo ocioso: {cupo[0]}"
        ruteo.enviar(root, "decision", "check", f"[oportunidades] ({len(nuevos)}): {detalle}")
        flags.append(f"PO: [oportunidades] {len(nuevos)} items "
                     f"({', '.join(e for _, e in nuevos)})")
    firma = "\n".join(c for _, c in items) + (f"\ncupo:{cupo[1]}" if cupo[1] else "")
    if items:
        opo["firma"] = firma
    else:
        opo.pop("firma", None)
    return lineas, flags


def _corte_arranque(estado: dict, today: datetime.datetime) -> datetime.datetime:
    """Corte = primera corrida guardada en el estado; sin estado, la fija hoy."""
    raw = estado.get("corte_arranque") if isinstance(estado, dict) else None
    if isinstance(raw, str):
        try:
            return datetime.datetime.strptime(raw, FMT)
        except ValueError:
            pass
    estado["corte_arranque"] = today.strftime(FMT)
    return today


def _desde_corte(m: Message, corte: datetime.datetime) -> bool:
    """R5 (fix 1): el mensaje cuenta si es posterior al corte de arranque
    (momento de la primera corrida, en estado). Fecha ilegible: cuenta (no
    se pierde un pendiente por un formato malo)."""
    try:
        return datetime.datetime.strptime(m.sent, FMT) >= corte
    except ValueError:
        return True


def _posterior(pm2: str, m2: Message, pm: str, m: Message,
                 orden: dict[tuple[str, str], int]) -> bool:
    """M-629 (R4 fix 1): mismo buzón manda el orden de fila; entre buzones,
    la fecha (el PO responde en el buzón del PM, que se enumera primero)."""
    o1, o2 = orden[(pm, m.id)], orden[(pm2, m2.id)]
    if o2 != o1:
        if o2 > o1:
            return True
        try:
            t1 = datetime.datetime.strptime(m.sent, FMT)
            t2 = datetime.datetime.strptime(m2.sent, FMT)
        except ValueError:
            return False
        return t2 >= t1
    return False


def _fecha_estricta(m2: Message, m: Message) -> bool:
    try:
        return datetime.datetime.strptime(m2.sent, FMT) > datetime.datetime.strptime(m.sent, FMT)
    except ValueError:
        return False


_CACHE_DECISIONES: dict = {}


def _decisiones_pendientes(root: str, corte: datetime.datetime) -> list[tuple[str, Message]]:
    """Pendientes que exigen acción sin salida observable (OBLIGACION-ABIERTA, R2-R5)."""
    todas: list[tuple[str, Message]] = [(pm, m) for pm in mailboxes(root)
                                        for m in messages(root, pm)]
    cerrados = al_dueno.recibos_cerrados(root)
    clave = (os.path.abspath(root), corte, tuple((pm, m.id, m.text, m.unread) for pm, m in todas), tuple(sorted(cerrados)))
    if clave in _CACHE_DECISIONES:
        return _CACHE_DECISIONES[clave]
    orden = {(pm, m.id): i for i, (pm, m) in enumerate(todas)}
    citas: dict[str, list[tuple[str, Message]]] = {}
    for pm2, m2 in todas:
        for cid in re.findall(r"\bM-\d+\b", m2.text):
            citas.setdefault(cid, []).append((pm2, m2))
    mergeadas = al_dueno.prs_mergeadas(root)
    exigentes = [(pm, m) for pm, m in todas
                 if al_dueno.exigente(m, root, pm, mergeadas, cerrados) and _desde_corte(m, corte)]
    pendientes = []
    for pm, m in exigentes:
        pat = re.compile(r"\b" + re.escape(pm) + r"\s+" + re.escape(m.id) + r"\b")
        if not any((pm2, m2) != (pm, m)
                   and (pat.search(m2.text) or pm2 in (pm, m.sender)) and (
                       re.match(r"\[respuesta\](?:\s|$)", m2.text, re.I)
                       and (orden[(pm2, m2.id)] > orden[(pm, m.id)] if pm2 == pm
                            else _fecha_estricta(m2, m))
                       or m2.sender not in SISTEMA
                       and _posterior(pm2, m2, pm, m, orden))
                   for pm2, m2 in citas.get(m.id, ())):
            pendientes.append((pm, m))
    if len(_CACHE_DECISIONES) > 8: _CACHE_DECISIONES.clear()
    _CACHE_DECISIONES[clave] = pendientes
    return pendientes


def diagnostico(root: str, today: datetime.datetime | None = None,
                db_path: str | None = None) -> tuple[list[str], list[str]]:
    """Diagnóstico EJEC-DP para `check`: buzon, vigilancia, enjambre y opportunities.
    Escala pendientes y [al-dueño] al asistente (`al_dueno.escala`/`alarma`); el
    corte de la primera corrida evita escalar lo previo. Retorna (lineas, flags)."""
    today = today or datetime.datetime.now().astimezone()
    lineas: list[str] = []
    flags: list[str] = []
    db = None  # el diagnóstico ya no abre bases: `db_path` queda por compatibilidad
    try:
        estado = _cargar_estado(root)
        corte = _corte_arranque(estado, today)
        wakes = _lineas_wakes(root)  # semántica legacy: cuenta todas las wakes
        pendientes = _decisiones_pendientes(root, corte)
        for pm in mailboxes(root):
            noleidos = [m for m in messages(root, pm) if m.unread]
            linea, flag = _diagnostico_buzon(root, pm, noleidos, wakes,
                                             _sesion_registrada(root, pm), today,
                                             pendientes)
            lineas.append(linea)
            if flag:
                flags.append(flag)
        asis = al_dueno.asistente(root)
        le, fe = al_dueno.escala(root, pendientes, today, asis)
        lineas.extend(le)
        flags.extend(fe)
        la, fa = al_dueno.alarma(root, corte, today, asis)
        lineas.extend(la)
        flags.extend(fa)
        gestion = _gestion_de(root)
        if not gestion:
            lineas.append("vigilancia: sin STATUS junto al buzón, solo buzón")
            _guardar_estado(root, estado)  # R5 fix 1: persiste el corte aunque no haya STATUS
            return lineas, flags
        if reposo.pasada_muda(estado, today):  # primera pasada tras despertar: muda
            _guardar_estado(root, estado); return lineas, flags
        filas = _filas_status(gestion)
        previo = _previo_vigilancia(estado)
        lanz = lanzables(gestion)  # una sola lista: check, cupo ocioso y F2
        cupo_lineas, cupo_detalle, cupo_firma = _cupo_ocioso(
            root, gestion, today, estado, lanz, filas)
        for parte in (_vigilancia(root, gestion, today, estado, filas),
                      _enjambre(root, gestion, today, db, estado, filas),
                      _oportunidades(root, gestion, today, db, estado, filas, previo, lanz, (cupo_detalle, cupo_firma)),
                      gate_cola.seccion_check(root, gestion, today)):
            lineas.extend(parte[0])
            flags.extend(parte[1])
        lineas.extend(cupo_lineas)
        lineas.extend(_sin_barrido(root, gestion))
        _guardar_estado(root, estado)
    finally:
        try:
            if db is not None:
                db.close()
        except Exception:
            pass
    return lineas, flags


def check(root: str, max_hours: float, today: datetime.datetime | None = None) -> list[str]:
    today = today or datetime.datetime.now().astimezone()
    flags = []
    with contextlib.suppress(Exception):  # DESPERTAR-PENDIENTE: best-effort, nunca rompe el check
        import despertar
        despertar.retomar_pendientes(root)
    for pm in mailboxes(root):
        seen = set()
        vivos = messages(root, pm)
        entregados = _conteo_wakes(root, pm, [m.id for m in vivos], lineas=_lineas_wakes(root))
        for m in vivos:
            if m.id in seen:
                flags.append(f"{pm}: {m.id} repeats")
            seen.add(m.id)
            if not m.unread:
                continue
            age = age_hours(m.sent, today)
            if age is None:
                flags.append(f"{pm}: {m.id} has an unreadable date {m.sent!r}")
            elif age > max_hours:
                estado = "entregado sin ack hace" if entregados[m.id] else "unread for"
                flags.append(f"{pm}: {m.id} from {m.sender} {estado} {age:.0f} h")
    flags.extend(unregistered.sin_registro(root, today))
    flags.extend(alarma_servicio())
    return flags


def _kick(root: str) -> None:
    """EJEC-P3: dispara el barrido desde check/lanzar, sin Programador de tareas (D-15)."""
    if not any(e.get("project") for e in launch_records(root)):
        return  # sin repo conocido, nada que barrer
    # El barrido es del núcleo: no depende de qué harness esté usando el buzón.
    barrido = os.path.join(str(_paths.SCRIPTS), "barrido.py")
    subprocess.Popen([sys.executable, barrido, "--kick", root],
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL, start_new_session=(os.name == "posix"))


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("send", help="write a message to another PM's mailbox")
    s.add_argument("root")
    s.add_argument("--to", required=False)
    s.add_argument("--from", dest="sender", required=True)
    s.add_argument("text", nargs="?")
    s.add_argument("--msg", default=None,
                   help="alias del texto posicional (error si viene con texto o sin texto)")
    s.add_argument("--pide", default=None, help="tipo de autorización; resuelve el destino")
    s.add_argument("--ticket", default=None)
    s.add_argument("--head", default=None)
    s.add_argument("--reemplazo", action="append", default=[])
    r = sub.add_parser("read", help="print a PM's unread messages")
    r.add_argument("root")
    r.add_argument("pm")
    r.add_argument("--todos", action="store_true",
                   help="imprime también las leídas del archivo vivo (no el archivado)")
    a = sub.add_parser("ack", help="mark messages read, after acting on them")
    a.add_argument("root")
    a.add_argument("pm")
    a.add_argument("ids", nargs="+")
    a.add_argument("--sesion", default=None, help="id de sesión: identidad contra .pm-sessions.json")
    p = sub.add_parser("pending", help="la línea del buzón propio con no leídos, o nada")
    p.add_argument("root")
    p.add_argument("--titulo", "--buzon", dest="titulo", default=None,
                   help="título de la sesión (el buzón solo si lo nombra exacto)")
    p.add_argument("--sesion", default=None,
                   help="id de sesión (el último buzón que esa sesión leyó)")
    rl = sub.add_parser("relevada", help="si una sesión PM/PO fue reemplazada: vigente, relevada o ajena")
    rl.add_argument("root")
    rl.add_argument("--sesion", required=True, help="id de sesión a evaluar")
    rl.add_argument("--db", default=None, help="base del harness (por defecto, la del servicio)")
    c = sub.add_parser("check", help="flag messages unread for too long")
    c.add_argument("root")
    c.add_argument("--max-hours", type=float, default=4)
    c.add_argument("--sin-barrido", action="store_true",
                   help="no dispara el barrido (lo usa `barrido.py`)")
    h = sub.add_parser("hook", help="for a harness hook: prints `pending`, never fails")
    h.add_argument("root", nargs="?", default=None,
                   help="carpeta de buzones; sin ella se resuelve desde el cwd")
    g = sub.add_parser("registrar", help="da de alta la sesion de este buzon en su harness")
    g.add_argument("root")
    g.add_argument("buzon")
    g.add_argument("--harness", required=True,
                   help="nombre del adapter; el harness del servicio usa su alta propia --pm")
    g.add_argument("--sesion", required=True, help="id de sesion en ese harness")
    lz = sub.add_parser("lanzar", help="encola un dev para el lanzador del servicio")
    lz.add_argument("root")
    lz.add_argument("--pm", required=True, help="PM dueño, ej. PM-ui")
    lz.add_argument("--ticket", required=True, help="id del ticket, ej. CAL-25")
    lz.add_argument("--prompt", required=True, help="ruta al prompt del dev")
    lz.add_argument("--from", dest="sender", default=None, help="quien pide el lanzamiento (por defecto, el PM)")
    lz.add_argument("--repo", dest="project", help="repositorio de aplicación (por defecto, repo del directorio actual)")
    lz.add_argument("--linea", help="rama pm/<línea>; por defecto, la línea abierta del PM (se abre si no tiene)")
    lz.add_argument("--harness", help="nombre del adapter; por defecto, el del servicio")
    lz.add_argument("--retry", action="store_true", help="devolución explícita del PM tras revisar una entrega; no salta pedidos activos o inciertos")
    args = ap.parse_args(argv)

    try:
        if args.cmd not in ("lanzar", "hook"):  # lanzar has its own check; a hook never fails
            args.root = mailbox_arg(args.root, create=args.cmd == "send")
        if args.cmd == "lanzar":
            print(lanzar(args.root, args.pm, args.ticket, args.prompt, args.sender, retry=args.retry, project=args.project, linea=args.linea, harness=args.harness))
            proyectos.suelto("lanzar", args.root)  # FONDO-A-EVENTOS: el tick corre ya
            return 0
        elif args.cmd == "send":
            if (args.msg is None) == (args.text is None):
                raise ValueError("send necesita el texto posicional o --msg, no ambos ni ninguno")
            if args.pide:
                import autorizacion
                print(autorizacion.pedir(args.root, args.pide, args.ticket,
                                         args.msg if args.msg is not None else args.text,
                                         args.sender, args.head, args.reemplazo))
                return 0
            if not args.to:
                raise ValueError("send necesita --to (o --pide)")
            destino_valido.validar_cli(args.root, args.to)
            print(send(args.root, args.to, args.sender,
                       args.msg if args.msg is not None else args.text))
        elif args.cmd == "read":
            print(read(args.root, args.pm, todos=args.todos))
        elif args.cmd == "ack":
            missing = ack_propio(args.root, args.pm, args.ids, sesion=args.sesion)
            if missing:
                print(f"not found: {' '.join(missing)}", file=sys.stderr)
                return 2
            print("ok")
        elif args.cmd == "check":
            reposo_macos.instalar()  # RELOJ-SIN-REPOSO R3: fuente de reposo desde el arranque del check
            flags = check(args.root, args.max_hours)
            lineas, mas = diagnostico(args.root)
            if not args.sin_barrido:
                _kick(args.root)
            for l in lineas:
                print(l)
            for f in flags + mas:
                print(f"FLAG {f}")
            if not flags and not mas:
                print("ok")
            return 1 if (flags or mas) else 0
        elif args.cmd == "pending":
            out = pending(args.root, buzon_propio(args.root, titulo=args.titulo, sesion=args.sesion),
                          sesion=args.sesion)
            if out:
                print(out)
        elif args.cmd == "relevada":
            estado, buzon, vigente = relevo_estado(args.root, args.sesion, args.db)
            if estado == "relevada":
                print(f"relevada {buzon} {vigente}")
            elif estado == "vigente":
                print(f"vigente {buzon}")
            else:
                print("ajena")
        elif args.cmd == "registrar":
            import despertar
            entry = despertar.registrar_sesion(args.root, args.buzon, args.harness, args.sesion)
            print(f"{plain(args.buzon)}: {entry['harness']} {entry['id']}")
        else:
            try:
                evento = json.load(sys.stdin)
            except ValueError:
                evento = None
            try:
                sid = evento.get("session_id") if isinstance(evento, dict) else None
                sid = sid if isinstance(sid, str) else None
                if args.root is None:  # IDENTIDAD-POR-REGISTRO: misma primitiva que `relay quien`
                    root, buzon = identidad(os.getcwd(), sid)
                    out = pending(root, buzon, sesion=sid) if buzon else ""
                else:
                    buzon = buzon_propio(args.root)  # hook del harness: solo la variable de entorno
                    out = pending(mailbox_arg(args.root), buzon, sesion=sid) if buzon else ""
            except Exception as e:  # a hook must never block the session
                out = f"[inbox] error: {e}"
            if out:
                print(out.replace("[inbox]", "Buzón", 1))
    except (ValueError, FileNotFoundError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
