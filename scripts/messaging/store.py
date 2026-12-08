"""ESTRUCTURA-CORTE-INBOX: filas, envío y lectura de mensajes del buzón."""
from __future__ import annotations

import contextlib
import datetime
import fcntl
import glob
import json
import os
import re
import subprocess
import sys
import threading
import uuid
from dataclasses import dataclass
from pathlib import Path

from core import rust_puente

import messaging.to_owner as al_dueno
import messaging.recipient as destino_valido
import core.projects as proyectos
import core.roles as roles
import messaging.routing as ruteo
from core.records import (FINAL, LANZAR_DIR, SIN_ENTREGA, VIVOS, _LEGADO,
                           launch_records, sesiones, vivo)  # CORTE-CAPAS-MAILBOX: capa 0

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


def estado_celda(celdas: list[str]) -> str:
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
    if etiqueta.group(1).lower() == "listo" and sender.startswith("dev-"):
        raise ValueError("[listo] is emitted by `dev_worktree entregar` on accept; devs never send it by hand")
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
    # RUST-25 (M-311): no Python pre-read; relay-notify classifies rows.
    faltan = set(rust_puente.llamar("inbox ack", {
        "accion": "ack", "root": root, "pm": pm, "ids": sorted(ids),
        "when": stamp, "actor": actor,
    })["faltan"])
    return sorted(faltan)


def ack_propio(root, pm, ids, when=None, sesion=None) -> list[str]:
    """M-1838: fail-closed con buzon_propio (env o sesión del registro), sin otra identidad."""
    from messaging.mailbox import buzon_propio, plain  # diferido: mailbox importa este módulo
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


# RUST-25 bridge host: the queue writers left by `worktree/transition.py`.
# No transition table and no state derivation here, only the file primitives
# (no bridge endpoint until RUST-94), the lock, and the merge-and-forward
# entry points of the former `transicionar` callers. Writers reach the
# bridge through `proyectar_recibo`; anything else keeps plain JSON files.

_bloqueo_hilo = threading.local()

_SUFIJOS = (".json.discarded", ".json.blocked", ".claim", ".json", ".delivery")

_TERMINALES = ("closed", "descartado")

# Sources the retired table allowed to move back toward open, per action.
# Anything else (delivered, terminal, foreign, missing) refused, as before.
_MOVIBLES_AL_ABIERTO = {
    "sin_entrega": ("encolado", "bloqueado", "lanzado", "en_gate"),
    "lanzado": ("encolado", "en_gate"),
}


@contextlib.contextmanager
def launch_lock_unico(root: str):
    """The launch queue lock; fails at once if this thread already holds it.

    `flock` is not reentrant: taking it twice in the same thread hung the
    process (INTEGRAR-SIN-AUTOBLOQUEO). Other processes keep waiting.
    """
    if getattr(_bloqueo_hilo, "activo", False):
        raise ValueError("launch_lock already taken in this thread: it does not nest")
    from worktree.state import lanzar_modulo  # lazy: the queue owns its lock path (R7)
    _candado_path = lanzar_modulo()._candado_path  # single place building the queue path
    os.makedirs(os.path.dirname(_candado_path(root)), exist_ok=True)
    with open(_candado_path(root), "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        _bloqueo_hilo.activo = True
        try:
            yield
        finally:
            _bloqueo_hilo.activo = False


def abrir_estado(path, modo="r", **kwargs):
    """Open a queue file; the same manager `open` returns."""
    return open(path, modo, **kwargs)


def crear_dir_estado(path):
    """Create the queue directory; same as `makedirs(..., exist_ok=True)`."""
    os.makedirs(path, exist_ok=True)


def mover_estado(origen, destino, *, atomico=True):
    """Move a queue entry: `os.replace` or `os.rename`, as the caller chose."""
    (os.replace if atomico else os.rename)(origen, destino)


def borrar_estado(path, *, falta_ok=False):
    """Delete a queue entry; `falta_ok` mirrors the caller's old `except`."""
    try:
        os.remove(path)
    except FileNotFoundError:
        if not falta_ok:
            raise


def _cuerpo_recibo(root: str, ruta: str, vigente: dict) -> dict:
    """Bridge payload for a receipt path."""
    nombre = os.path.basename(ruta)
    pid = nombre.split(".json")[0].split(".delivery")[0]
    carga = {k: v for k, v in vigente.items() if not k.startswith("_")}
    carga["id"] = pid
    carga["_sufijo"] = next((s for s in _SUFIJOS if ruta.endswith(s)), "")
    carga["_ruta"] = ruta
    return {"id": pid, "datos": carga, "inbox": root,
            "actor": vigente.get("por") or vigente.get("actor") or "relay-py",
            "origen": "messaging.store"}


def _proyectar(root: str, ruta: str, vigente: dict) -> dict:
    """Forward one receipt to the bridge; return the projected receipt."""
    cuerpo = _cuerpo_recibo(root, ruta, vigente)
    try:
        return rust_puente.llamar("request transition", cuerpo)
    except RuntimeError as exc:
        raise ValueError(f"projection of {cuerpo['id']} failed: {exc}") from exc


def _ruta_delivery(root: str, pid: str) -> str | None:
    """Live `.delivery`, else archived; None without receipt."""
    base = os.path.join(str(root), LANZAR_DIR)
    viva = os.path.join(base, f"{pid}.delivery")
    if os.path.isfile(viva):
        return viva
    archivo = os.path.join(base, "archivo")
    candidatos = []
    try:
        for dirpath, _, filenames in os.walk(archivo):
            if f"{pid}.delivery" in filenames:
                candidatos.append(os.path.join(dirpath, f"{pid}.delivery"))
    except OSError:
        pass
    return sorted(candidatos)[0] if candidatos else None


def _leer_delivery(root: str, pid: str) -> dict | None:
    ruta = _ruta_delivery(root, pid)
    if ruta is None:
        return None
    try:
        with open(ruta, encoding="utf-8") as f:
            datos = json.load(f)
    except (OSError, ValueError):
        return None
    return datos if isinstance(datos, dict) else None


def mostrar_recibo(root: str, pid: str) -> dict | None:
    """Single reader: `relay request show`; the `.delivery` file wins there too."""
    if not pid:
        return None
    try:
        datos = rust_puente.llamar("request show", {"id": pid, "inbox": str(root)})
    except RuntimeError:  # no binary, or an installed one older than `request show`
        datos = _leer_delivery(root, pid)  # same answer: the file wins in the bridge too
    return datos if isinstance(datos, dict) else None


def escribir_estado(path, datos: dict) -> dict:
    """Queue writes: receipt paths go through the bridge, others stay JSON."""
    texto = str(path)
    if os.sep + LANZAR_DIR + os.sep in texto:
        root = texto.split(os.sep + LANZAR_DIR + os.sep, 1)[0]
        return _proyectar(root, texto, datos)
    import messaging.mailbox as inbox  # lazy: one JSON writer for non-receipts
    inbox.write_request(texto, datos)
    return datos


def proyectar_recibo(root: str, pid: str, a: str | None = None, **datos):
    """Merge `datos` into the receipt and forward it to the bridge."""
    cambio = datos.pop("_cambio", "el recibo cambió durante la transición; reintenta")
    esperado = datos.pop("_esperado", None)
    commit = datos.pop("_commit", None)
    ruta_dada = datos.pop("_path", None)
    quitar = datos.pop("_quitar", ())
    if "status" in datos:
        raise ValueError("proyectar_recibo: the state goes in `a`, not in the data")
    with launch_lock_unico(root):
        from worktree.state import receipt  # lazy, as `git` below: one path rule (`_id`)
        ruta = str(ruta_dada or receipt(root, pid))
        # The CAS photo (`_esperado`) comes from the file everywhere
        # (register, deliver), so the re-read must too: the bridge only
        # sees projected receipts (DB + `.delivery`), while queue-stage
        # receipts and direct file updates would spuriously mismatch.
        try:
            with open(ruta, encoding="utf-8") as f:
                vigente = json.load(f)
        except OSError:
            vigente = {}
        if not isinstance(vigente, dict):
            vigente = {}
        if esperado is not None and vigente != esperado:
            raise ValueError(cambio)
        if vigente.get("status") in _TERMINALES:
            raise ValueError(f"el recibo está en «{vigente.get('status')}»: solo se actualizan recibos abiertos")
        if not vigente.get("status") and a is None:
            raise ValueError("falta una entrega con commit")
        if a in ("sin_entrega", "lanzado") and vigente.get("status") not in _MOVIBLES_AL_ABIERTO[a]:
            # The retired table only moved open receipts back: every other
            # source (delivered, terminal, foreign, missing) refused, and the
            # old `except ValueError` guards rely on that refusal.
            de = vigente.get("status") or "lanzado"
            raise ValueError(f"transición {de} → {a} no permitida")
        if a == "closed" and not vigente.get("verified") and datos.get("sin_merge") is not True:
            raise ValueError("pasar a closed sin retiro verificado no está permitido")
        if a == "en_gate" and vigente.get("status") == "sin_entrega":
            # The receipt fallen to `sin_entrega` returns to the gate only
            # with the worktree HEAD (same proof as `deliver`); looked up
            # lazily so the unit double on `worktree.state.git` applies.
            from worktree.state import git
            directorio = vigente.get("directory")
            try:
                head = git(directorio, "rev-parse", "HEAD") if directorio else None
            except ValueError:
                head = None
            if not commit or head != commit:
                raise ValueError("pasar a en_gate desde sin_entrega exige el commit del worktree del pedido")
        vigente.setdefault("id", pid)
        if a is not None:
            vigente["status"] = a
        for clave in quitar:
            vigente.pop(clave, None)
        vigente.update(datos)
        recibo = _proyectar(root, ruta, vigente)
    return recibo


# Single reader via bridge; derivation stays next to the writer.
ESTADOS = (
    "encolado", "bloqueado", "lanzado", "en_gate", "entregado", "integrado",
    "registrado", "firmado", "mergeado", "cerrado", "sin_entrega", "descartado",
    "superseded", "excepcion",
)

# Con recibo ya entregado; vivo solo si el dev corre o su gate espera.
CON_RECIBO = frozenset({"entregado", "integrado", "registrado", "firmado", "mergeado",
                        "cerrado", "descartado", "superseded", "excepcion"})
ABIERTOS = VIVOS | frozenset({"encolado", "bloqueado"})
TERMINALES = frozenset({"cerrado", "sin_entrega", "descartado", "superseded"})
RETIRABLES = frozenset({"encolado", "lanzado", "en_gate"})
CON_PR = frozenset({"registrado", "firmado", "mergeado"})

_SUFIJOS_COLA = (".json", ".json.claim", ".json.blocked", ".json.discarded")

def _clave(ruta: str) -> str:
    try:
        return os.path.realpath(ruta or "")
    except (OSError, ValueError):
        return os.path.normpath(ruta or "")


class MemoLectura:
    """One refresh: receipts, queue, gate, signatures, lines, quota."""

    def __init__(self, gestion: str):
        self.gestion, self.root = gestion, os.path.join(gestion, "inbox")
        self._recibos: dict = {}
        self._por_ticket: dict = {}
        self._por_ruta: dict = {}
        self._lanzamientos: dict = {}
        self._procesados: dict = {}
        self._firmas: dict = {}
        self._cola: dict = {}
        self._pedidos: dict = {}
        self._pedidos_error: dict = {}
        self._gate: dict = {}
        self._lotes: dict = {}
        self._veredictos: dict = {}
        self._lineas: dict = {}
        self._filas: dict = {}
        self._indices: dict = {}
        self.vivos: dict = {}  # conteo del cupo ya hecho en esta pasada
        self.estados: dict = {}  # vida ya derivada en esta pasada, por pedido

    def recibos(self, root: str) -> dict:
        clave = _clave(root)
        if clave not in self._recibos:
            self._recibos[clave] = _recibos_de(clave)
        return self._recibos[clave]

    def refrescar_recibos(self, root: str) -> None:
        self._recibos.pop(_clave(root), None)

    def por_ticket(self, root: str) -> dict:
        clave = _clave(root)
        if clave not in self._por_ticket:
            indice = {}
            for pid, (datos, path) in self.recibos(clave).items():
                ticket = datos.get("ticket")
                if ticket:
                    indice.setdefault(ticket, (datos, path))
            self._por_ticket[clave] = indice
        return self._por_ticket[clave]

    def por_ruta(self, root: str) -> dict:
        clave = _clave(root)
        if clave not in self._por_ruta:
            self._por_ruta[clave] = {
                os.path.basename(path): datos
                for datos, path in self.recibos(clave).values()}
        return self._por_ruta[clave]

    def procesados(self, root: str) -> set:
        clave = _clave(root)
        if clave not in self._procesados:
            try:
                import messaging.mailbox as inbox  # perezoso: inbox importa este módulo
                self._procesados[clave] = inbox.devs_procesados(clave)
            except Exception:
                self._procesados[clave] = set()
        return self._procesados[clave]

    def modulo_lanzar(self):
        if not hasattr(self, "_lanzar"):
            from worktree import state as nucleo  # perezoso: el núcleo no importa este módulo al cargar
            self._lanzar = nucleo.lanzar_modulo()
        return self._lanzar

    def lanzamientos(self, root: str) -> list:
        clave = _clave(root)
        if clave not in self._lanzamientos:
            self._lanzamientos[clave] = launch_records(clave)
        return self._lanzamientos[clave]

    def pedidos(self, gestion: str, estricto: bool = False) -> list:
        clave = _clave(gestion)
        if clave not in self._pedidos:
            try:
                import gate.queue as gate_cola  # perezoso: la cola no se abre fuera del refresco
                self._pedidos[clave] = gate_cola._leer(clave)
            except Exception as exc:
                self._pedidos[clave] = []
                self._pedidos_error[clave] = exc
        if estricto and clave in self._pedidos_error:
            raise self._pedidos_error[clave]
        return self._pedidos[clave]

    def cola(self, root: str) -> dict:
        ck = _clave(root)
        if ck not in self._cola:
            base, index = os.path.join(ck, LANZAR_DIR), {}
            for sufijo in _SUFIJOS_COLA:
                estado = ("descartado" if sufijo.endswith(".discarded")
                          else "bloqueado" if sufijo.endswith(".blocked") else "encolado")
                for path in sorted(glob.glob(os.path.join(base, "*" + sufijo))):
                    try:
                        datos = json.loads(Path(path).read_text(encoding="utf-8"))
                    except (OSError, ValueError):
                        continue
                    if not isinstance(datos, dict):
                        continue
                    nombre = os.path.basename(path).split(".json")[0]
                    for pid in (datos.get("id"), nombre):
                        if pid:
                            index.setdefault(pid, estado)
                    ticket = datos.get("ticket")
                    if ticket:
                        index.setdefault("ticket:" + str(ticket), estado)
            self._cola[ck] = index
        return self._cola[ck]

    def en_cola(self, root: str, pid, ticket) -> str | None:
        index = self.cola(root)
        if pid:
            return index.get(pid)
        return index.get("ticket:" + str(ticket)) if ticket else None

    def en_gate_idx(self, gestion: str, pedidos=None) -> set:
        ck = _clave(gestion)
        if ck not in self._gate:
            try:
                import gate.queue as gate_cola  # perezoso: la cola no se abre fuera del refresco
                vivos = gate_cola.VIVOS
            except Exception:
                vivos = ("encolado", "corriendo")
            index = set()
            for p in (self.pedidos(gestion) if pedidos is None else pedidos):
                if (isinstance(p, dict) and p.get("tipo") == "entrega"
                        and p.get("estado") in vivos):
                    for k in (p.get("request_id"), p.get("ticket")):
                        if k:
                            index.add(str(k))
            self._gate[ck] = index
        return self._gate[ck]

    def firmas(self, gestion: str) -> list:
        ck = _clave(gestion)
        if ck not in self._firmas:
            ruta = Path(ck) / ".sesiones" / "aprobaciones.jsonl"
            try:
                self._firmas[ck] = [
                    f for f in (json.loads(l) for l in
                                ruta.read_text(encoding="utf-8").splitlines())
                    if isinstance(f, dict)]
            except (OSError, UnicodeError, ValueError):
                self._firmas[ck] = []
        return self._firmas[ck]

    def _lote(self, project: str):
        ck = _clave(project)
        if ck not in self._lotes:
            lote = None
            try:
                if not project:  # sin repo no hay barrido: manda el doble
                    raise OSError("sin proyecto")
                from core import main as refmain  # perezoso: main es la única ref leída
                sha = refmain.sha(ck)
                done = subprocess.run(
                    ["git", "-C", ck, "for-each-ref",
                     "--format=%(refname:short) %(objectname)", "refs/heads/"],
                    capture_output=True, text=True)
                if done.returncode:  # git no leyó el repo: no es un barrido vacío
                    raise OSError(done.stderr or "for-each-ref falló")
                ramas = {}
                for linea in done.stdout.splitlines():
                    rama, _, head = linea.partition(" ")
                    if rama and head:
                        ramas[rama] = head
                done = subprocess.run(
                    ["git", "-C", ck, "for-each-ref", "--format=%(refname:short)",
                     "--merged=" + refmain.REF, "refs/heads/"],
                    capture_output=True, text=True)
                if done.returncode:  # sin merged fiable tampoco hay veredicto propio
                    raise OSError(done.stderr or "for-each-ref falló")
                mergeadas = set(done.stdout.split())
                lote = (ramas, mergeadas, sha)
            except Exception:
                lote = None
            self._lotes[ck] = lote
        return self._lotes[ck]

    def veredicto(self, project: str, branch: str, base: str | None):
        if not branch:
            return None
        clave = (_clave(project), branch, base)
        if clave not in self._veredictos:
            lote = self._lote(project)
            if lote is None:
                import messaging.mailbox as inbox  # perezoso: el doble de los tests vive aquí
                self._veredictos[clave] = inbox._linea_en_main(project, branch, base)
            else:
                ramas, mergeadas, sha = lote
                head = ramas.get(branch)
                if head is None:
                    self._veredictos[clave] = ""  # rama retirada: no está activa
                elif base and head == base:
                    self._veredictos[clave] = None  # recién abierta: activa sin commits
                else:
                    self._veredictos[clave] = sha if sha and branch in mergeadas else None
        return self._veredictos[clave]

    def lineas(self, root: str) -> list:
        ck = _clave(root)
        if ck not in self._lineas:
            salida = []
            for path in sorted(glob.glob(os.path.join(ck, ".lineas", "*.json"))):
                try:
                    datos = json.loads(Path(path).read_text(encoding="utf-8"))
                except (OSError, ValueError):
                    continue
                if (isinstance(datos, dict) and datos.get("branch")
                        and self.veredicto(datos.get("project") or "",
                                           datos.get("branch") or "",
                                           datos.get("base")) is None):
                    salida.append(datos)
            self._lineas[ck] = salida
        return self._lineas[ck]

    def indice(self, gestion: str):
        ck = _clave(gestion)
        if ck not in self._indices:
            from worktree.state import IndiceRecibos  # perezoso: el núcleo no importa este módulo al cargar
            self._indices[ck] = IndiceRecibos(os.path.join(ck, "inbox"))
        return self._indices[ck]

    def filas_status(self, gestion: str) -> list:
        ck = _clave(gestion)
        if ck not in self._filas:
            import messaging.mailbox as inbox  # perezoso: inbox importa este módulo
            from board.status import con_indice_recibos  # perezoso: status importa el motor de entrega
            with con_indice_recibos(self.indice(gestion)):
                self._filas[ck] = inbox._filas_status(ck, lector=self)
        return self._filas[ck]


_recibos_por_firma: dict = {}


def _rutas_recibos(root: str) -> list:
    base = Path(root) / LANZAR_DIR
    try:
        rutas = list(base.glob("*.delivery"))
    except OSError:
        rutas = []
    try:
        rutas += list((base / "archivo").rglob("*.delivery"))
    except OSError:
        pass
    return sorted(set(rutas))


def _recibos_de(root: str) -> dict:
    """Cheap snapshot by signature; content comes from the bridge."""
    from core import lecturas as _indice  # perezoso: la firma vive con el índice
    ck, sello = os.path.realpath(root), _indice.firma_recibos(root)
    anterior = _recibos_por_firma.get(ck)
    if anterior is None or anterior[0] != sello:
        recibos = {}
        rutas = _rutas_recibos(root)
        try:  # PANEL-RECIBOS-LOTE: one bridge call; an older binary falls back per id
            lote = rust_puente.llamar("request show", {"ids": [p.stem for p in rutas], "inbox": str(root)})["recibos"]
        except (RuntimeError, KeyError, TypeError):
            lote = {}
        for path in rutas:
            datos = lote[path.stem] if path.stem in lote else mostrar_recibo(root, path.stem)
            if not isinstance(datos, dict):
                continue
            recibos[datos.get("id") or path.stem] = (datos, str(path))
        anterior = _recibos_por_firma[ck] = (sello, recibos)
    return anterior[1]


def _entrada(root: str, pedido, lector=None) -> dict:
    if isinstance(pedido, dict):
        return pedido
    pid = str(pedido)
    registros = lector.lanzamientos(root) if lector is not None else launch_records(root)
    return next((e for e in registros if e.get("id") == pid), {"id": pid})


def _en_cola(root: str, pid, ticket, lector=None) -> str | None:
    if lector is not None:
        return lector.en_cola(root, pid, ticket)
    base = os.path.join(root, LANZAR_DIR)
    for sufijo in _SUFIJOS_COLA:
        estado = ("descartado" if sufijo.endswith(".discarded")
                  else "bloqueado" if sufijo.endswith(".blocked") else "encolado")
        for path in sorted(glob.glob(os.path.join(base, "*" + sufijo))):
            try:
                datos = json.loads(Path(path).read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if not isinstance(datos, dict):
                continue
            nombre = os.path.basename(path).split(".json")[0]
            if (pid and (datos.get("id") == pid or nombre == pid)) or \
                    (not pid and ticket and datos.get("ticket") == ticket):
                return estado
    return None


def _recibo(root: str, pid, ticket, ruta=None, lector=None) -> dict | None:
    if not pid and not ticket:
        return None
    objetivo = os.path.basename(str(ruta)) if ruta else None
    if lector is not None:
        if pid:
            found = lector.recibos(root).get(pid)
            if found:
                return found[0]
            if objetivo:
                return lector.por_ruta(root).get(objetivo)
            return None
        return lector.por_ticket(root).get(ticket, (None,))[0] if ticket else None
    if pid:
        datos = mostrar_recibo(root, pid)
        if datos is None:
            # Legado con id interno distinto del archivo: la foto lo indexa igual.
            datos = _recibos_de(root).get(pid, (None,))[0]
        if datos is not None:
            return datos
        if not objetivo:
            return None
        return next((d for d, p in _recibos_de(root).values()
                     if os.path.basename(p) == objetivo), None)
    if ticket:
        return next((datos for datos, _ in _recibos_de(root).values()
                     if datos.get("ticket") == ticket), None)
    return None


def _en_gate(root: str, pid, ticket, pedidos, lector=None) -> bool:
    if not pid and not ticket:
        return False
    try:
        import gate.queue as gate_cola  # perezoso: la cola no se abre en el camino recibido
    except Exception:
        return False
    gestion = os.path.dirname(os.path.abspath(root))
    if pedidos is None:
        if lector is not None:
            return str(pid or ticket) in lector.en_gate_idx(gestion)
        try:
            pedidos = gate_cola._leer(gestion)
        except Exception:
            return False
    if lector is not None:
        return str(pid or ticket) in lector.en_gate_idx(gestion, pedidos)
    return any(p.get("tipo") == "entrega"
               and ((pid and p.get("request_id") == pid)
                    or (not pid and ticket and p.get("ticket") == ticket))
               and p.get("estado") in gate_cola.VIVOS
               for p in pedidos if isinstance(p, dict))


def _firmado(root: str, pr, lector=None) -> bool:
    if pr is None:
        return False
    gestion = os.path.dirname(os.path.abspath(root))
    if lector is not None:
        filas = lector.firmas(gestion)
    else:
        ruta = Path(gestion) / ".sesiones" / "aprobaciones.jsonl"
        try:
            filas = [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines()]
        except (OSError, UnicodeError, ValueError):
            return False
    return any(isinstance(f, dict) and f.get("pr") == pr
               and f.get("por") in ("po", "tecnica") for f in filas)


def estado_recibo(root: str, pedido, *, recibo=None, puerto=None, pedidos=None,
           db_path=None, desconocidos=None, lector=None) -> str:
    """Uno de `ESTADOS`. El recibo manda; sin memo rige el camino de hoy (puente)."""
    from worktree import state as nucleo  # perezoso: el núcleo no importa este módulo al cargar
    entry = _entrada(root, pedido, lector)
    pid, ticket, sit, sid = (entry.get("id"), entry.get("ticket"),
                             entry.get("status"), entry.get("session"))
    datos = _recibo(root, pid, ticket, recibo, lector)
    # `lanzado` con sesión no dice si el dev sigue vivo: lo decide el puerto (abajo).
    if datos is not None and not (sid and datos.get("status") == "lanzado"):
        sit = datos.get("status")
        # MOTOR-RECIBO-UNICO: nace encolado y cubre hasta cerrado, sin sufijos.
        if sit in ("encolado", "bloqueado", "lanzado", "en_gate", "sin_entrega"):
            return sit
        if sit == "closed":
            return "cerrado"
        if sit in SIN_ENTREGA:
            return "superseded" if sit == "superseded" else "descartado"
        if datos.get("excepcion"):
            return "excepcion"
        if datos.get("merged_at"):
            return "mergeado"
        pr = datos.get("pr")
        if _firmado(root, pr, lector):
            return "firmado"
        if datos.get("linea_integrada"):
            return "integrado"
        return "registrado" if pr else "entregado"

    # Sin recibo materializado, el sufijo de la cola dice el estado. Esta
    # lectura se retira en RUST-94, cuando migre su último lector (PLAN §6.2).
    en_cola = _en_cola(root, pid, ticket, lector) if datos is None else None
    if en_cola:
        if en_cola == "encolado" and any(e.get("id") == pid
                                         for e in launch_records(root)):
            return "lanzado"  # el registro de lanzamiento manda sobre el sufijo
        return en_cola

    if sit not in FINAL and _en_gate(root, pid, ticket, pedidos, lector):
        return "en_gate"

    if sit in SIN_ENTREGA:
        return "superseded" if sit == "superseded" else "descartado"
    if sit == "closed":
        return "cerrado"
    if not pid:
        if desconocidos is not None:
            desconocidos.append(pid or "")
        return "lanzado"  # fail-closed para el cupo; sin id no hay observación

    if _procesado(root, sid, lector):
        return "sin_entrega"
    try:
        if puerto is None:
            modulos = (lector.modulo_lanzar() if lector is not None
                       else nucleo.lanzar_modulo())  # perezoso: lanzar importa wake_nucleo
            puerto = modulos._puerto(entry, root, db_path=db_path)
        corriendo = bool(puerto.activas(root, [entry]))
    except Exception:
        if desconocidos is not None:
            desconocidos.append(pid)
        return "lanzado"  # fail-closed: sin puerto no se inventa vida ni muerte
    # SESION-NACE-MUERTA: único punto de decisión. `pedido_abierto` y `estado_pedido`
    # heredan de aquí, sin preguntarle al predicado por su cuenta.
    if corriendo and nucleo.nacio_muerta(root, entry):
        return "sin_entrega"
    return "lanzado" if corriendo else "sin_entrega"


def retirar_huerfanos(root: str, *, registros=None, lector=None, puerto=None,
                      db_path: str | None = None) -> list[str]:
    """Retira a `superseded` los recibos huérfanos: en vuelo, sin commit, con
    pedido más nuevo y sin sesión viva. Devuelve los ids retirados."""

    from core.records import pedido_mas_nuevo, sesion_viva  # perezoso: este módulo lo importa capa 0 al cargar
    from worktree import state as nucleo  # perezoso: el núcleo no importa este módulo al cargar

    registros = registros if registros is not None else (
        lector.lanzamientos(root) if lector is not None else launch_records(root))
    por_id = {e.get("id"): e for e in registros if isinstance(e, dict) and e.get("id")}
    recibos = lector.recibos(root) if lector is not None else _recibos_de(root)
    retirados = []
    for pid, (datos, _path) in sorted(recibos.items()):
        if datos.get("status") not in RETIRABLES or datos.get("commit"):
            continue
        nuevo = pedido_mas_nuevo(root, datos.get("ticket"), pid, registros=registros)
        if nuevo is None:
            continue
        entry = dict(por_id.get(pid, {}))
        entry.setdefault("session", datos.get("session"))
        observable = puerto
        if observable is None and entry.get("session"):
            try:  # vía pública del lanzador: sin acceso a nombres privados ajenos
                observable = nucleo.lanzar_modulo().puerto_de_sesion(
                    entry, root, db_path=db_path)
            except Exception:
                continue  # sin puerto no se inventa muerte
        if sesion_viva(entry, root, puerto=observable):
            continue
        motivo = f"recibo huérfano: pedido {nuevo}"
        if datos.get("status") == "en_gate":
            # TABLA no permite en_gate → superseded: `sin_entrega` es el puente.
            proyectar_recibo(root, pid, "sin_entrega", motivo=motivo)
        proyectar_recibo(root, pid, "superseded", superseded_by=nuevo, motivo=motivo)
        retirados.append(pid)
    return retirados


def _procesado(root: str, sid: str | None, lector=None) -> bool:
    """El reap ya procesó la sesión: terminal, igual que siempre."""
    if not sid:
        return False
    if lector is not None:
        return sid in lector.procesados(root)
    try:
        import messaging.mailbox as inbox  # perezoso: inbox importa status, que importa el motor de entrega
        return sid in inbox.devs_procesados(root)
    except Exception:
        return False


def abierto(estado: str, *, retry: bool = False) -> bool:
    """¿El pedido sigue abierto? `--retry` ignora un recibo no final, como siempre."""
    if estado in TERMINALES:
        return False
    return (estado in ABIERTOS or estado in _LEGADO
            or (not retry and estado in CON_RECIBO))

