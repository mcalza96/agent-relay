"""ESTRUCTURA-CORTE-INBOX: filas, envío y lectura de mensajes del buzón."""
from __future__ import annotations

import datetime
import fcntl
import glob
import os
import re
import sys
import uuid
from dataclasses import dataclass

from core import rust_puente

import messaging.to_owner as al_dueno
import messaging.recipient as destino_valido
import core.projects as proyectos
import core.roles as roles
import messaging.routing as ruteo
from core.records import sesiones  # CORTE-CAPAS-MAILBOX

try:
    import core.config as gestion  # type: ignore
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
                     "vigilante", "vigia", "gate-cola", "mergear", "aprobar",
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
    import core.roles as roles  # PO-ALIAS: «PO» es el rol, no un buzón; lo ocupa quien diga la configuración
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
    """The mailbox for a CLI argument: the repo (its .agent-relay/local.toml names it) or the folder.

    A wrong path must fail, never read as an empty mailbox (2026-11-05).
    """
    arg = os.path.abspath(arg)
    if gestion and os.path.exists(os.path.join(arg, ".git")):
        arg = os.path.abspath(gestion.inbox_root(arg))
    if not create and not os.path.isdir(arg):
        raise FileNotFoundError(f"no existe el buzón {arg}")
    return arg


def ensure_mailbox(folder: str) -> None:
    """Create a missing folder only if its repo's .agent-relay/local.toml names it.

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
    """The mailbox named by the .agent-relay/local.toml of the repo holding path, even if gone.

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


def gestion_de(root: str) -> str | None:
    """Carpeta de gestion si la raiz es su inbox (tiene epic-*/STATUS.md al lado)."""
    g = os.path.dirname(os.path.abspath(root))
    import board.status as status
    if status.hay_status(g):
        return g
    return None


def estado(celdas: list[str]) -> str:
    """La celda State de una fila de STATUS (misma lectura para todos los lectores)."""
    return celdas[3].strip() if len(celdas) > 3 else ""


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
    # Keep the orphan-root guard that _locked_update used to apply: the Rust
    # writer creates the folder, so validation has to happen before the bridge.
    ensure_mailbox(root)
    # RUTEO-POR-CLASE: un emisor de sistema sin clase no tiene destino declarado.
    clase = clase or ruteo.clase_de(text)
    if sender in SISTEMA and clase is None:
        raise ValueError(f"remitente de sistema {sender!r} requiere clase de ruteo; usa ruteo.enviar")
    if clase is not None:
        ruteo.validar_clase(clase)
    ruteo.validar_entrada(root, to, sender, text)  # PM → po: solo lo que pide
    destino_valido.validar(root, to)  # antes de crear el archivo
    text = " ".join(text.split()).replace("|", "\\|")
    # BLQ-SIN-PREGUNTA: se reclasifica antes de escribir, no se descarta.
    text = ruteo.reclasificar_entrada(root, to, sender, text)
    if not text:
        raise ValueError("empty message")
    if not (etiqueta := ETIQUETA_RE.match(text)) or etiqueta.group(1) not in ETIQUETAS: raise ValueError("message must start with an allowed label")
    if not NAME.match(sender):
        raise ValueError(f"bad sender {sender!r}")
    adv = _aviso_imperativo(text)
    if adv:
        print(f"advertencia: [aviso] con imperativo '{adv}' — si pide hacer algo usa [encargo] (references/inbox.md)", file=sys.stderr)

    # RUST-30 bridge: relay-notify is the only writer of `inbox/*.md`.
    # The event key carries a nonce to preserve the old behaviour: every
    # `send` wrote a row, even when the text was repeated.
    # PO-ALIAS: base wrote through path_of, which resolves the PO role to
    # its occupant; the bridge must receive the resolved mailbox, not the role.
    pm = roles.po(root) if to == roles.PO_POR_DEFECTO else to
    mid = rust_puente.llamar("inbox send", {
        "accion": "send", "root": root, "pm": pm, "sender": sender,
        "texto": text, "when": when or now(), "pedido": "",
        "evento": f"{text}#{uuid.uuid4().hex}",
    })["id"]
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

    path = path_of(root, pm)
    if not os.path.exists(path):
        return sorted(ids)
    # The Rust writer skips unparsable rows; keep the warning and the
    # "reported as missing" contract of Python's ack, without writing here.
    marcables, vistos, saltados = [], set(), set()
    with open(path, encoding="utf-8") as f:
        for linea in f:
            m = ROW.match(linea)
            if not m or m.group(1) not in ids:
                continue
            if parse(linea):
                vistos.add(m.group(1))
                marcables.append(m.group(1))
            else:
                print(f"aviso: fila {m.group(1)} no parseada, se salta", file=sys.stderr)
                saltados.add(m.group(1))
    marcables += [i for i in ids if i not in vistos and i not in saltados]
    # RUST-30 bridge: relay-notify writes the read marks.
    faltan = set(rust_puente.llamar("inbox ack", {
        "accion": "ack", "root": root, "pm": pm, "ids": marcables,
        "when": stamp, "actor": actor,
    })["faltan"])
    return sorted(faltan | (saltados - vistos))


def ack_propio(root, pm, ids, when=None, sesion=None) -> list[str]:
    """M-1838: fail-closed con buzon_propio (env o sesión del registro), sin otra identidad."""
    from messaging.identity import buzon_propio, plain  # diferido: identidad lee este módulo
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

