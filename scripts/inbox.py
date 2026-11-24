#!/usr/bin/env python3
"""One mailbox per PM so they can tell each other what they need to know (references/inbox.md).
Each inbox/<PM>.md is one row per message; the last cell is `unread` until `ack`. `pending` is injected in
PM turns, `check` flags unread mail and runs the diagnostic; see --help for send/read/ack/hook/lanzar. Exit: 0
ok, 1 flagged, 2 usage error.
"""
from __future__ import annotations

import argparse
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

import gate_cola, pm_sessions
import umbrales
import al_dueno
from dw.congela import exigir_descongelado
# Elegibilidad en un solo lugar (CUPO-OCIOSO R4). El tope único lo lee
# lanzables de wake_nucleo.MAX_GLOBAL; CUPO_TOPE_DEV se borró de aquí y de allí.
from lanzables import (_archivos_ticket, _deps_fila,
                       _entregas_abiertas, _lanzables_y_oportunidades_datos, lanzables)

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
# AVISOS-VIEJOS: cita de PR en el cuerpo («PR N» o «pr:…#N»).
PR_CITA_RE = re.compile(r"\bPR\s*#?\s*(\d+)\b|\bpr:[^\s]*?#(\d+)\b", re.IGNORECASE)


def etiqueta(m: Message) -> str | None:
    """Etiqueta inicial del mensaje, o None si no exige respuesta.

    AVISOS-VIEJOS: la etiqueta es el prefijo (`re.match` tras espacios):
    un `[bloqueo]` citado en el cuerpo de un `[aviso]` no cuenta. Un solo
    punto: toda clasificación de pendiente pasa por aquí, sin duplicar la
    lógica del prefijo.
    """
    mm = re.match(r"\s*\[(decisi[oó]n-due[ñn]o|bloqueo)\]", m.text or "",
                  re.IGNORECASE)
    if not mm:
        return None
    return "decision" if mm.group(1).lower().startswith("decisi") else "bloqueo"


def _prs_mergeadas(root: str) -> set[int]:
    """PRs mergeadas según el registro local, sin red nueva.

    AVISOS-VIEJOS: un recibo `closed` con PR es una entrega integrada por el
    flujo único; si el dato no está en local, se escala como hoy.
    """
    mergeadas: set[int] = set()
    for path in glob.glob(os.path.join(root, ".lanzar", "*.delivery")):
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        pr = datos.get("pr") if isinstance(datos, dict) else None
        if (isinstance(datos, dict) and datos.get("status") == "closed"
                and isinstance(pr, int) and not isinstance(pr, bool)):
            mergeadas.add(pr)
    return mergeadas


def _cita_pr_mergeada(texto: str, mergeadas: set[int]) -> bool:
    """¿Cita el mensaje una PR mergeada en el registro local?"""
    if not mergeadas:
        return False
    citas = {int(n) for par in PR_CITA_RE.findall(texto or "") for n in par if n}
    return bool(citas & mergeadas)
# R5 (rework claude M-679, fix 2): remitentes del sistema. Sus [bloqueo]
# (wake avisa «[bloqueo] PM-x M-N sin leer», barrido/lanzador/check también
# emiten) nunca exigen respuesta ni responden: no se escala la escalada.
SISTEMA = frozenset({"check", "wake", "barrido", "lanzador"})
ETIQUETAS = frozenset("encargo|decisión-dueño|al-dueño|aviso|bloqueo|reporte|listo|técnica|aceptación|respuesta|oportunidades".split("|")); ETIQUETA_RE = re.compile(r"^\[([^\]]+)\](?:\s|$)")

@dataclass
class Message:
    id: str
    sender: str
    sent: str
    text: str
    read: str

    @property
    def unread(self) -> bool:
        return self.read == "unread"

    def row(self) -> str:
        return f"| {self.id} | {self.sender} | {self.sent} | {self.text} | {self.read} |"

def now() -> str:
    return datetime.datetime.now().astimezone().strftime(FMT)


def path_of(root: str, pm: str) -> str:
    if not NAME.match(pm):
        raise ValueError(f"bad mailbox name {pm!r}: use the PM's name, e.g. PM-ui")
    return os.path.join(root, f"{pm}.md")


def parse(text: str) -> list[Message]:
    found = []
    for line in text.splitlines():
        m = ROW.match(line)
        if m:
            cells = [c.strip() for c in CELL.split(m.group(2))]
            if len(cells) == 4:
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
    """Highest id this mailbox ever had in inbox/archivo/. Archiving moves rows out of the live
    file, so numbering from the live file alone gave out the same id twice (M-192 on 2026-11-04)."""
    top = 0
    for path in glob.glob(os.path.join(root, "archivo", "*.md")):
        m = ARCHIVED.match(os.path.basename(path))
        if m and m.group("pm") == pm:
            with open(path, encoding="utf-8") as f:
                top = max([top] + [int(x.id[2:]) for x in parse(f.read())])
    return top


def mailbox_arg(arg: str, create: bool = False) -> str:
    """The mailbox for a CLI argument: the repo (its .scrum.toml names the mailbox) or the folder.

    A wrong path must fail, never read as an empty mailbox: on 2026-11-05 `read <repo> PO` answered
    «no unread messages» while the PO had mail in gestion/inbox.
    """
    arg = os.path.abspath(arg)
    if gestion and os.path.exists(os.path.join(arg, ".git")):
        arg = os.path.abspath(gestion.inbox_root(arg))
    if not create and not os.path.isdir(arg):
        raise FileNotFoundError(f"no existe el buzón {arg}")
    return arg


def ensure_mailbox(folder: str) -> None:
    """Create a missing mailbox folder only if it is the one its repo's .scrum.toml names.

    A stale path (a long-running service, a plist, a prompt from before a move) would otherwise
    recreate the old folder and leave an orphan mailbox nobody reads: on 2026-11-05 it happened
    twice, at the repo root in the morning and in portafolio/gestion/ after the move at 12:54.
    """
    folder = os.path.abspath(folder)
    if os.path.isdir(folder):
        return
    named = named_mailbox(folder)
    if named and named != folder:
        raise FileNotFoundError(f"no existe el buzón {folder}; el de su repo es {named}")
    os.makedirs(folder, exist_ok=True)


def pause(root: str) -> dict | None:
    """The pause in force, or None. `inbox/.pausa` holds `<owner PM> <ticket> [why]` on its first
    line. While it exists nobody launches devs or nudges PMs except the owner's, and the sweep keeps
    running: it is what notices the owner stopped. An empty file is a pause without owner, which the
    sweep reports to the PO. 2026-11-05: ORDEN-5 paused by bootout of the sweep; PM-calidad stopped
    with the pause on and nobody noticed for an hour."""
    try:
        with open(os.path.join(root, ".pausa"), encoding="utf-8") as f:
            words = (f.readline().split() + [None, None])[:2]
    except FileNotFoundError:
        return None
    owner = words[0] if words[0] and words[0].startswith("PM") else None
    return {"owner": owner, "ticket": words[1] if owner else None}


def named_mailbox(path: str) -> str | None:
    """The mailbox that the .scrum.toml of the repo holding path names, even if path is gone.

    A path from before a move (portafolio/gestion/inbox) still names today's mailbox through its
    repo; None outside a repo or without gestion.py.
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


def send(root: str, to: str, sender: str, text: str, when: str | None = None) -> str:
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
        ids = [int(m.id[2:]) for m in parse(old)] + [_archived_max(root, to)]
        mid = f"M-{max(ids) + 1}"
        row = Message(mid, sender, when or now(), text, "unread").row()
        return old.rstrip("\n") + "\n" + row + "\n", mid

    mid = _locked_update(path_of(root, to), change)
    # ASISTENTE-DUENO: [decisión-dueño] y [al-dueño] llegan SIEMPRE al asistente.
    asis = al_dueno.asistente(root)
    if (DECISION_RE.search(text) or al_dueno.AL_DUENO_RE.search(text)) and to != asis and sender != asis:
        send(root, asis, sender, text, when)
    return mid


def ack(root: str, pm: str, ids: list[str], when: str | None = None) -> list[str]:
    """Mark ids read; returns only the ids this mailbox never had. Idempotent: an id already read,
    here or archived (archivar only moves read rows), keeps its first stamp and is not an error."""
    stamp = when or now()
    archived = _archived_max(root, pm)

    def change(old: str):
        wanted, out = set(ids), []
        for line in old.splitlines():
            m = ROW.match(line)
            if m and m.group(1) in wanted:
                msg = parse(line)[0]
                if msg.unread:
                    msg.read = stamp
                    line = msg.row()
                wanted.discard(msg.id)
            out.append(line)
        return "\n".join(out) + "\n", sorted(i for i in wanted
                                               if not (i[2:].isdigit() and int(i[2:]) <= archived))

    path = path_of(root, pm)
    if not os.path.exists(path):
        return sorted(ids)
    return _locked_update(path, change)


def read(root: str, pm: str) -> str:
    unread = [m for m in messages(root, pm) if m.unread]
    if not unread:
        return f"{pm}: no unread messages."
    lines = [f"{m.id} · from {m.sender} · {m.sent}\n  {m.text.replace(chr(92) + '|', '|')}"
             for m in unread]
    ids = " ".join(m.id for m in unread)
    return "\n".join(lines) + f"\nAfter acting on them: inbox.py ack {root} {pm} {ids}"


def buzon_propio(root: str, titulo: str | None = None, sesion: str | None = None,
                 db_path: str | None = None) -> str | None:
    """AGENT_RELAY_BUZON, el buzón propio de esta sesión, o el título si nombra un buzón
    exacto. Con identidad conocida (destinatario o firmantes) el candidato tiene que estar
    entre ellos y el título no vale como respaldo: una sesión firmada PO que leyó PM-a
    para revisarlo recibe el aviso de PO si alguna vez lo leyó, o nada; nunca PM-a. Sin
    identidad conocida, la última lectura de la sesión y luego el título. Sin base o con
    falla, cae al título y luego a nada."""
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env:
        return env
    records = pm_sessions.registry(root) if sesion else None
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
            return None if records is not None and pm_sessions.managed(cand) else cand
        if con_identidad:
            return None
    titulo = (titulo or "").strip()
    if records is not None and pm_sessions.managed(plain(titulo)):
        return None
    return titulo if titulo in mailboxes(root) else None


# SESION-RELEVADA (2026-11-20): una sesión de PM reemplazada no puede seguir
# actuando. El guard pregunta aquí (nunca lee el registro él mismo) y bloquea
# lo que muta estado cuando la respuesta es `relevada`.
_TITULO_PM = re.compile(r"^\s*(PO|PM-[\w.-]+)")


def _titulo_sesion(sesion: str, db_path: str | None = None) -> str | None:
    """El buzón que la sesión reclama por su título de opencode, o None.

    Solo cuenta si nombra un buzón gestionado (`PM-*`, `PO`, con sufijos como
    `PM-auditoria (relevo)`). Sin base, sin columna o sin título, None.
    """
    import sqlite3
    db_file = db_path or os.environ.get("OPENCODE_DB") or os.path.expanduser(
        "~/.local/share/opencode/opencode.db")
    if not db_file or not os.path.exists(db_file):
        return None
    try:
        with closing(sqlite3.connect(f"file:{db_file}?mode=ro", uri=True)) as db:
            fila = db.execute("select title from session_v2 where id = ?", (sesion,)).fetchone()
    except Exception:
        return None
    if not fila or not fila[0]:
        return None
    m = _TITULO_PM.match(str(fila[0]))
    if not m:
        return None
    buzon = plain(m.group(1))
    return buzon if pm_sessions.managed(buzon) else None


def relevo_estado(root: str, sesion: str, db_path: str | None = None) -> tuple[str, str | None, str | None]:
    """(estado, buzon, vigente) de una sesión frente al registro de PM/PO.

    - `vigente`: la sesión ES la registrada para su buzón.
    - `relevada`: reclama un buzón gestionado con registro a nombre de otra
      sesión (`vigente` trae ese ID para el mensaje del guard).
    - `ajena`: no reclama ningún buzón gestionado con registro (dev, fuera de
      relay, buzón sin alta): el guard la deja pasar.
    El reclamo sale de `AGENT_RELAY_BUZON`, el título o la última lectura
    (misma base que `buzon_propio`); el registro decide. Nunca falla: sin
    base o con falla, `ajena`.
    """
    sesion = (sesion or "").strip()
    if not sesion:
        return ("ajena", None, None)
    try:
        records = pm_sessions.registry(root)
    except Exception:
        return ("ajena", None, None)
    for pm, entry in records.items():
        if isinstance(entry, dict) and entry.get("id") == sesion and not entry.get("creating"):
            return ("vigente", pm, sesion)
    reclamos: list[str] = []
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env and pm_sessions.managed(plain(env)):
        reclamos.append(plain(env))
    try:
        titulo = _titulo_sesion(sesion, db_path)
    except Exception:
        titulo = None
    if titulo and titulo not in reclamos:
        reclamos.append(titulo)
    try:
        leido, _ = _buzon_por_sesion(root, sesion, db_path)
    except Exception:
        leido = None
    if leido and pm_sessions.managed(plain(leido)) and plain(leido) not in reclamos:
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


def texto_usuario(fila) -> str:
    """El texto que la persona escribió, donde sea que opencode lo haya guardado: `text`
    o las partes de `content`."""
    try:
        datos = json.loads(fila[0]) if fila else {}
    except ValueError:
        return fila[0]
    if not isinstance(datos, dict):
        return ""
    partes = datos.get("content") if isinstance(datos.get("content"), list) else []
    return datos.get("text") or "".join(c.get("text", "") for c in partes if isinstance(c, dict))


def destinatario(db, sid: str) -> str | None:
    """Identidad explícita al abrir el primer prompt: TO: <buzón> o Eres PM-<línea>."""
    fila = db.execute("select data from session_message where session_id = ? and type = 'user'"
                      " order by time_created limit 1", (sid,)).fetchone()
    texto = texto_usuario(fila)
    token = r"[\w-]+(?:\.[\w-]+)*"
    m = (re.match(r"[\s\"'`]*TO:\s*(" + token + r")", texto)
         or re.match(r"[\s\"'`]*[Ee]res\s+(?:(?:el|la)\s+)?((?:PM|Director)-" + token + r"|PO)(?![\w-]|\.[\w-])", texto))
    return plain(m.group(1)) if m else None


def firmantes(db, sid: str) -> set[str]:
    """Los nombres con que la sesión firma sus envíos (`--from <nombre>`): quién es cuando
    ningún `TO:` lo dice. Por qué (2026-11-03): el PO, abierto a mano, leyó el buzón de
    PM-ui y se llevó sus avisos."""
    firma = re.compile(r"inbox\.py\s+send\b[^\n;&|]*?--from[=\s]+[\"']?([\w.-]+)")
    filas = db.execute("select data from session_message where session_id = ? and type = 'assistant'"
                       " and data like '%--from%'", (sid,))
    return {plain(n) for (datos,) in filas for cmd in commands(datos) for n in firma.findall(cmd)}


_READ = re.compile(r"inbox\.py\s+read\s+(?P<root>\"[^\"]+\"|'[^']+'|\S+)\s+(?P<pm>[\w.-]+)(?![\w.-])")


def _buzon_por_sesion(root: str, sesion: str, db_path: str | None = None) -> tuple[str | None, bool]:
    """(Último buzón propio de esta raíz que la sesión leyó, identidad conocida).

    Solo mensajes `assistant` de esa sesión; la ruta debe resolver a esta raíz; si leyó
    varios, el más reciente entre los que su identidad permite. Con identidad
    (destinatario o firmantes, la misma lectura que usa el barrido para no llevarse
    avisos ajenos), una lectura de revisión no cuenta: se salta y se sigue hacia atrás.
    Sin identidad, la última lectura gana. Sin base o con falla, (None, False); nunca
    falla."""
    sesion = (sesion or "").strip()
    if not sesion:
        return None, False
    import sqlite3
    db_file = db_path or os.environ.get("OPENCODE_DB") or os.path.expanduser("~/.local/share/opencode/opencode.db")
    if not db_file or not os.path.exists(db_file):
        return None, False
    real = os.path.realpath(root)
    cajas = set(mailboxes(root))
    with closing(sqlite3.connect(f"file:{db_file}?mode=ro", uri=True)) as db:
        try:
            a = destinatario(db, sesion)
            firmas = firmantes(db, sesion)
            rows = db.execute(
                "select m.data, s.directory from session_message m"
                " join session_v2 s on s.id = m.session_id"
                " where m.session_id = ? and m.type = 'assistant'"
                " order by m.time_created desc limit 500", (sesion,)).fetchall()
        except sqlite3.Error:
            return None, False
    permitidos = ({a} if a else set()) | set(firmas or ())
    for data, cwd in rows:
        for cmd in reversed(commands(data)):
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


def pending(root: str, buzon: str | None = None) -> str:
    if buzon not in mailboxes(root):
        return ""
    unread = [m for m in messages(root, buzon) if m.unread]
    if not unread:
        return ""
    ids = ", ".join(m.id for m in unread)
    return (f"[inbox] {buzon}: {len(unread)} sin leer ({ids}), el más antiguo {unread[0].sent}. "
            f"Léelos antes que nada: inbox.py read {root} {buzon}")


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


@contextmanager
def launch_lock(root: str):
    """El mismo candado protege encolado, reserva de cupo y registro de sesión."""
    os.makedirs(os.path.join(root, ".lanzar"), exist_ok=True)
    with open(os.path.join(root, ".lanzar", ".lanzar.lock"), "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        yield


def write_request(path: str, data: dict) -> None:
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump({k: v for k, v in data.items() if not k.startswith("_")}, f, ensure_ascii=False)
    os.replace(tmp, path)


def devs_procesados(root: str) -> set[str]:
    """Devs que reap_finished ya procesó (inbox/.lanzar/.aviso-dev): el registro que evita avisar
    dos veces y el único que autoriza borrar su sesión, así que también dice que ya no corren."""
    try:
        with open(os.path.join(root, ".lanzar", ".aviso-dev"), encoding="utf-8") as f:
            return {line.strip() for line in f if line.strip()}
    except FileNotFoundError:
        return set()


def launch_records(root: str) -> list[dict]:
    try:
        with open(os.path.join(root, ".lanzar", "log"), encoding="utf-8") as f:
            return [json.loads(line) for line in f if line.strip()]
    except FileNotFoundError:
        return []


def _review_pending(root: str, entry: dict, db_path: str) -> bool:
    """Una entrega o un turno exitoso requiere devolución explícita del PM."""
    expected = entry.get("expected")
    if expected:
        report = os.path.join(os.path.dirname(os.path.abspath(root)), expected)
        since = datetime.datetime.fromisoformat(entry["ts"]).timestamp()
        if os.path.isfile(report) and os.path.getmtime(report) >= since:
            return True
    if os.path.isfile(db_path) and entry.get("session"):
        import sqlite3
        with closing(sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)) as db:
            row = db.execute(
                "select time_busy, time_idle from session_v2 where id = ?", (entry["session"],)
            ).fetchone()
            if row and (row[1] or 0) >= (row[0] or 0):
                outcome = db.execute(
                    "select data from session_message where session_id = ? and type = 'idle' "
                    "order by time_created desc limit 1", (entry["session"],)
                ).fetchone()
                return bool(outcome and json.loads(outcome[0]).get("outcome") == "succeeded")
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
    """Encola un pedido en inbox/.lanzar/. Vuelve al instante con el id del pedido."""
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
        try: _puerto.cargar(os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "adapters")), harness)
        except (ValueError, LookupError) as exc: raise ValueError(f"harness invalido {harness!r}: usa el nombre del adapter (p. ej. opencode) o nada para el del servicio ({exc})") from exc
    # Solo <buzón>/.lanzar/ se observa: en otra carpeta el pedido queda varado sin error (2026-11-04).
    # Una raíz inexistente o que contiene inbox/ (o gestion/inbox) no es el buzón.
    def _is_repo_root(p: str) -> bool:
        if os.path.isdir(os.path.join(p, "inbox")):
            return True
        if gestion is not None:
            try:
                gr = gestion.raiz_gestion(p)
                if os.path.abspath(gr) != os.path.abspath(p) and os.path.isdir(os.path.join(gr, "inbox")):
                    return True
            except Exception:
                pass
        return False

    if _is_repo_root(root):
        hint = os.path.join(gestion.raiz_gestion(root), "inbox") if gestion else os.path.join(root, "inbox")
        raise ValueError(f"{root} es el proyecto, no el buzón; ¿quisiste decir {hint}?")
    if not os.path.isdir(root):
        raise ValueError(f"no existe el buzón {root}")
    if project is None:
        result = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True)
        project = result.stdout.strip() if result.returncode == 0 else ""
    project = os.path.realpath(project) if project else ""
    if not project or not gestion or os.path.realpath(gestion.inbox_root(project)) != os.path.realpath(root):
        raise ValueError("indica --repo con el repositorio de aplicación cuyo .scrum.toml apunta a este buzón")
    import dev_worktree
    linea = linea or dev_worktree.pm_line(root, pm, project)
    if linea:
        ln = dev_worktree.line(root, linea)
        if ln["pm"] != pm or os.path.realpath(ln["project"]) != project:
            raise ValueError(f"la línea {linea} es de {ln['pm']} en {ln['project']}")
    qdir = os.path.join(root, ".lanzar")
    os.makedirs(qdir, exist_ok=True)
    # un ticket no se encola dos veces (en cola, .claim o dev vivo): el segundo intento se rechaza.
    with launch_lock(root):
        for pat in (os.path.join(qdir, "*.json"), os.path.join(qdir, "*.json.claim")):
            for p in glob.glob(pat):
                if os.path.basename(p) == "log":
                    continue
                try:
                    with open(p, encoding="utf-8") as f:
                        d = json.load(f)
                    if d.get("ticket") == ticket:
                        raise ValueError(f"en cola, no reintentes, mira inbox/.lanzar/log (ticket {ticket} ya en {os.path.basename(p)})")
                except ValueError:
                    raise
                except Exception:
                    continue
        # 2) La ausencia de una sesión nueva en el runtime no demuestra que terminó.
        records = launch_records(root)
        previous = [e for e in records if e.get("ticket") == ticket]
        related = [e for e in previous if e.get("harness") in (None, "opencode")]  # otro harness no está en esta DB
        db_path = os.environ.get("OPENCODE_DB", os.path.expanduser("~/.local/share/opencode/opencode.db"))
        if related:
            import sqlite3
            # El reap borra la sesión del dev ya procesado (.aviso-dev): que falte en la DB no es incierto
            # (2026-11-17, M-525 y M-542).
            reaped = devs_procesados(root)
            if not os.path.exists(db_path):
                if any(e.get("title") for e in related):
                    raise ValueError(f"{ticket}: runtime no observable; reconcilia el pedido antes de reintentar")
            else:
                try:
                    with closing(sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)) as db:
                        for e in related:
                            row = db.execute("select time_busy, time_idle from session_v2 where id = ?", (e.get("session"),)).fetchone()
                            if row and (row[0] or 0) > (row[1] or 0):
                                raise ValueError(f"en cola, no reintentes, mira inbox/.lanzar/log (ticket {ticket} con dev vivo {e['session']})")
                            if row is None and e.get("title") and e.get("session") not in reaped:
                                raise ValueError(f"{ticket}: sesión {e['session']} no observable; requiere reconciliación")
                except sqlite3.Error as e:
                    raise ValueError(f"{ticket}: no se pudo verificar el runtime; no se reintenta: {e}") from e
        if previous and not retry:
            if _review_pending(root, previous[-1], db_path):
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
        # Un relanzamiento reemplaza la entrega anterior del ticket: sin esto el recibo viejo queda
        # en `delivered` para siempre (2026-11-10: 9 de 37 entregas abiertas eran intentos superados).
        if retry:
            for e in previous:
                old = os.path.join(qdir, f"{e.get('id')}.delivery")
                try:
                    with open(old, encoding="utf-8") as f:
                        receipt = json.load(f)
                except (OSError, ValueError):
                    continue
                if receipt.get("status") == "delivered":
                    receipt.update(status="superseded", superseded_by=uniq)
                    write_request(old, receipt)
        return uniq


# --- EJEC-DP: diagnostico de PM parado + vigilancia, todo en `check` (sin comando nuevo) ---
#
# Umbrales en UN solo lugar: scripts/umbrales.py (UMBRALES-UNICO, claves dp_*).
# Se leen con umbrales.leer(root) en cada llamada; sin dict propio aqui.
ESTADO_CHECK = ".check-estado.json"  # registro de enviados (sin duplicar nivel)
TICKET_RE = re.compile(r"([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)")


def _db_lectura(db_path: str | None = None):
    """Conexion de solo lectura a la base de opencode, o None sin base."""
    import sqlite3
    path = (db_path or os.environ.get("OPENCODE_DB")
            or os.path.expanduser("~/.local/share/opencode/opencode.db"))
    if not path or not os.path.exists(path):
        return None
    try:
        return sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    except Exception:
        return None


def _dev_buzon_vivo(root: str, buzon: str) -> bool:
    """Verifica que un pedido vigente tenga una sesión activa para este buzón."""
    import sqlite3

    db = _db_lectura()
    if db is None:
        return False
    # verified es el paso de cierre anterior al retiro del worktree.
    terminales = ("superseded", "finished", "closed", "descartado", "verified")
    try:
        with closing(db):
            procesados = devs_procesados(root)
            for pedido in launch_records(root):
                sid = pedido.get("session")
                if not sid or sid in procesados or pedido.get("status") in terminales:
                    continue
                activa = db.execute(
                    "select 1 from session_v2 where id = ? and time_archived is null"
                    " and coalesce(time_busy, 0) > coalesce(time_idle, 0)", (sid,),
                ).fetchone()
                if not activa:
                    continue
                destino = destinatario(db, sid)
                if destino in (None, "dev") and pedido.get("ticket"):
                    destino = f"dev-{pedido['ticket']}"
                if destino != buzon:
                    continue
                if pedido.get("id"):
                    recibo = os.path.join(root, ".lanzar", pedido["id"] + ".delivery")
                    try:
                        with open(recibo, encoding="utf-8") as f:
                            if json.load(f).get("status") in terminales:
                                continue
                    except FileNotFoundError:
                        pass
                return True
    except (OSError, ValueError, sqlite3.Error):
        return False
    return False


def _lineas_wakes(root: str) -> list[tuple[str, str, bool, list[str]]]:
    """(linea cruda, pm, es_woke, ids) por linea bien formada de `.wakes.log`.

    Formato que escribe `despertar_nucleo.registrar`: `<stamp> <pm> <what>`,
    con stamp de 3 tokens; `woke <sid> for <ids>` anuncia no-leidos a una sesion.
    """
    try:
        with open(os.path.join(root, ".wakes.log"), encoding="utf-8") as f:
            texto = f.read()
    except OSError:
        return []
    out = []
    for raw in texto.splitlines():
        partes = raw.split()
        if len(partes) < 4:
            continue
        ids: list[str] = []
        woke = len(partes) >= 8 and partes[4] == "woke" and partes[6] == "for"
        if woke:
            ids = partes[7:]
        out.append((raw, partes[3], woke, ids))
    return out


def _sesion_registrada(root: str, pm: str) -> str | None:
    """Id de sesion del buzon en `.pm-sessions.json` (cualquier harness), o None.

    Sin sesion registrada = sin sesion, distinto de atasco. No exige elegibilidad
    de checkout: el diagnostico mide actividad, no vigencia.
    """
    try:
        entrada = pm_sessions.registry(root).get(pm)
    except Exception:
        return None
    if isinstance(entrada, str):
        return entrada or None
    if isinstance(entrada, dict) and not entrada.get("creating"):
        return entrada.get("id") or None
    return None


def _ultima_actividad(db, sid: str | None):
    """max(time_created) de session_message en ms, o None sin datos."""
    if db is None or not sid:
        return None
    try:
        fila = db.execute("select max(time_created) from session_message where session_id = ?",
                          (sid,)).fetchone()
    except Exception:
        return None
    return fila[0] if fila and fila[0] is not None else None


def _conteo_wakes(root: str, pm: str, ids: list[str]) -> dict[str, int]:
    """Reenvíos por mensaje: wakes que nombran ese id para ese buzón sin ack.
    Lo que `wake` reenvía una y otra vez: pasado TOPE_REENVIOS, resumen + ATASCO
    aunque la sesión esté activa (M-598)."""
    lineas = _lineas_wakes(root)
    return {mid: sum(1 for _, p, woke, wids in lineas if woke and p == pm and mid in wids)
            for mid in ids}


def _tope_reenvios(root: str) -> float:
    """Tope M-598 desde UMBRALES-UNICO (R4 fix 4): reenvios sin ack antes del
    resumen + ATASCO con sesion activa."""
    return umbrales.leer(root)["dp_tope_reenvios"]


def resumen_wake(root: str, pm: str) -> str | None:
    """Resumen que `wake` entrega en vez del cuerpo cuando un sin-leer supera
    el tope de reenvíos sin ack (M-598): «tienes K pendientes: M-.., haz ack».
    ASISTENTE-DUENO (modo asistente): si el buzón es el del asistente y tiene
    [al-dueño] sin leer, el despertar le entrega la instrucción explícita de
    llevar la pregunta al dueño ahora por el canal directo de su harness, con
    el M-NNN y las opciones. None si no hay nada de eso (el wake entrega normal)."""
    noleidos = [m for m in messages(root, pm) if m.unread]
    if not noleidos:
        return None
    partes = []
    instr = al_dueno.instruccion(root, pm, noleidos)
    if instr:
        partes.append(instr)
    conteos = _conteo_wakes(root, pm, [m.id for m in noleidos])
    if any(n > _tope_reenvios(root) for n in conteos.values()):
        ids = ", ".join(m.id for m in noleidos)
        partes.append(f"tienes {len(noleidos)} pendientes: {ids}, haz ack")
    return " ".join(partes) if partes else None


def _diagnostico_buzon(root: str, pm: str, noleidos: list[Message], lineas: list, sid: str | None,
                       db, today: datetime.datetime,
                       pendientes: list[tuple[str, Message]] | None = None) -> tuple[str, str | None]:
    """(linea de diagnostico, flag de ATASCO o None) para un buzon.

    Atasco = sesion sin actividad hace mas de 15 min Y mismo sin-leer en 3+
    wakes (ambas; una sola no basta), o cualquier sin-leer con mas de
    dp_tope_reenvios wakes aunque la sesion este activa (M-598). Sin sesion
    registrada = sin sesion. Umbrales desde UMBRALES-UNICO (umbrales.leer).
    «Bloqueado por» = el PM tiene [bloqueo] ENVIADO por él y sin responder
    en cualquier buzón (R3: el [bloqueo] de un PM vive en el buzón del PO,
    no en mensajes propios).
    """
    u = umbrales.leer(root)
    ultimo = next((raw for raw, p, _, _ in reversed(lineas) if p == pm), None)
    conteos = _conteo_wakes(root, pm, [m.id for m in noleidos])
    if sid is None:
        sesion_txt, inactiva, mins = "sin sesion registrada", False, None
    elif db is None:
        sesion_txt, inactiva, mins = f"sesion {sid}: sin base", False, None
    else:
        tc = _ultima_actividad(db, sid)
        if tc is None:
            sesion_txt, inactiva, mins = f"sesion {sid}: sin actividad", True, None
        else:
            mins = (today.timestamp() * 1000 - tc) / umbrales.MS_POR_MIN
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
    if glob.glob(os.path.join(g, "epic-*", "STATUS.md")):
        return g
    return None


def _filas_status(gestion: str) -> list[tuple[str, str, list[str]]]:
    """[(epica, ticket, celdas)] de todos los STATUS activos. Reusa el parseo de
    cierre_auto (una sola semantica de fila); nunca STATUS-archivo."""
    import cierre_auto  # noqa: E402  (perezoso: cierre_auto importa inbox)
    filas = []
    for ruta in sorted(glob.glob(os.path.join(gestion, "epic-*", "STATUS.md"))):
        try:
            with open(ruta, encoding="utf-8") as f:
                texto = f.read()
        except OSError:
            continue
        epic = os.path.basename(os.path.dirname(ruta))
        for linea in texto.splitlines():
            celdas = cierre_auto._celdas(linea)
            if not celdas or len(celdas) < 4:
                continue
            if celdas[0].strip().lower() == "ticket":
                continue
            m = TICKET_RE.match(celdas[0].strip())
            if not m:
                continue
            filas.append((epic, m.group(1), celdas))
    return filas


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
    """STOP/`reported` quietos: a 30 min [bloqueo] SOLO al PO, a 60 min tambien
    al asistente. Sin duplicar avisos del mismo nivel (registro en estado).
    Umbrales desde UMBRALES-UNICO (umbrales.leer)."""
    u = umbrales.leer(root)
    asis = al_dueno.asistente(root)
    lineas, flags = [], []
    ahora = today.timestamp()
    vistos = estado.setdefault("vigilancia", {})
    if not isinstance(vistos, dict):
        vistos = estado["vigilancia"] = {}
    actuales = set()
    for epic, ticket, celdas in sorted(filas):
        motivo = _estado(celdas)
        if not _empieza(motivo, "stop", "reported"):
            continue
        actuales.add(ticket)
        huella = "|".join(celdas)
        reg = vistos.get(ticket)
        if not isinstance(reg, dict) or reg.get("hash") != huella:
            reg = {"epic": epic, "hash": huella, "visto": ahora, "po": False, "claude": False}
            vistos[ticket] = reg
        quieto = (ahora - reg["visto"]) / 60
        lineas.append(f"vigilancia: {ticket} ({epic}) quieto hace {quieto:.0f} min: {motivo}")
        if quieto >= u["dp_stop_min"] and not reg.get("po"):
            send(root, "PO", "check",
                 f"[bloqueo] {ticket} ({epic}) quieto hace {quieto:.0f} min: {motivo} "
                 "Revisa su STATUS o reasígnalo.")
            reg["po"] = True
            flags.append(f"PO: [bloqueo] {ticket} ({epic}) quieto hace {quieto:.0f} min")
        if quieto >= u["dp_po_claude_min"] and not reg.get("claude"):
            send(root, asis, "check",
                 f"[bloqueo] {ticket} ({epic}) quieto hace {quieto:.0f} min (ya avisado al PO): "
                 f"{motivo} Revisa su STATUS o reasígnalo.")
            reg["claude"] = True
            flags.append(f"{asis}: [bloqueo] {ticket} ({epic}) quieto hace {quieto:.0f} min")
    for ticket in [t for t in vistos if t not in actuales]:
        del vistos[ticket]
    return lineas, flags


def _devs_corriendo(root: str, db) -> dict:
    """pm -> [tickets] con sesion busy en la base (registros de lanzamiento)."""
    corriendo: dict = {}
    if db is None:
        return corriendo
    try:
        registros = launch_records(root)
    except Exception:
        return corriendo
    for e in registros:
        sid = e.get("session")
        if not sid:
            continue
        try:
            fila = db.execute("select time_busy, time_idle from session_v2 where id = ?",
                              (sid,)).fetchone()
        except Exception:
            continue
        if fila and (fila[0] or 0) > (fila[1] or 0):
            corriendo.setdefault(e.get("pm") or "?", []).append(e.get("ticket") or "?")
    return corriendo


def _enjambre(root: str, gestion: str, today: datetime.datetime, db, estado: dict,
              filas: list[tuple[str, str, list[str]]]) -> tuple[list[str], list[str]]:
    """Sin dev corriendo + sin actividad PM en 10 min + tickets open/pending en
    algun STATUS -> aviso al PO con minutos y lista; sin repetir.
    Umbral desde UMBRALES-UNICO (umbrales.leer)."""
    u = umbrales.leer(root)
    if db is None:
        return ["enjambre: sin base, no se evalúa"], []
    sids = []
    try:
        registros = pm_sessions.registry(root)
    except Exception:
        registros = {}
    for pm in registros:
        if pm_sessions.managed(pm):
            sid = _sesion_registrada(root, pm)
            if sid:
                sids.append(sid)
    ultima = None
    for sid in sids:
        tc = _ultima_actividad(db, sid)
        if tc is not None and (ultima is None or tc > ultima):
            ultima = tc
    abiertos = sorted({t for _, t, c in filas if _empieza(_estado(c), "open", "pending")})
    corriendo = _devs_corriendo(root, db)
    if ultima is None:
        return ["enjambre: sin actividad PM registrada, no se evalúa"], []
    quieto = (today.timestamp() * 1000 - ultima) / umbrales.MS_POR_MIN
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
    send(root, "PO", "check",
         f"[bloqueo] enjambre ocioso: sin dev corriendo y sin actividad PM hace {quieto:.0f} min; "
         f"abiertos/pending: {', '.join(abiertos)}. Revisa las oportunidades o reasigna.")
    enj["firma"] = firma
    return [base + "; avisado al PO"], \
        [f"PO: [bloqueo] enjambre ocioso hace {quieto:.0f} min (abiertos: {', '.join(abiertos)})"]


def _cupo_ocioso(root: str, gestion: str, today: datetime.datetime, estado: dict,
                 lanz: list[dict], filas: list[tuple[str, str, list[str]]]
                 ) -> tuple[list[str], str, str]:
    """Seccion de cupo del UNICO aviso: solo `motivo` None y quietud > umbral.

    No envia mensaje propio: `diagnostico` se lo pasa a `_oportunidades` para
    que viaje en el mismo `[oportunidades]` por periodo (sin mensaje paralelo).
    La firma es el conjunto de tickets, estable entre barridos.
    """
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


# --- PO-PROACTIVO: lista de oportunidades para el PO, todo en `check` ---
#
# En cada barrido `diagnostico` calcula una lista de oportunidades y despierta
# al PO con ella ([oportunidades], una linea por item con comando o accion),
# solo cuando la lista cambia (firma en `.check-estado.json`, como el enjambre)
# y nada cuando esta vacia. Sin mecanismo nuevo: reusa `_archivos_ticket`,
# los recibos `.lanzar/*.delivery`, las lineas `.lineas/*.json` y la
# vigilancia. Umbrales desde UMBRALES-UNICO (umbrales.leer).
OPO_TERMINAL = ("closed", "dropped", "descartado", "fusionado")


def _lineas_abiertas(root: str) -> list[dict]:
    """Lineas con `status` open de `.lineas/*.json` (las que el PM aun no cierra)."""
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
        if (isinstance(datos, dict) and datos.get("status", "open") == "open"
                and datos.get("branch")):
            lineas.append(datos)
    return lineas


def _pms_libres(root: str, db) -> list[str]:
    """PMs que pueden lanzar: sin tope por PM (dueño 2026-11-23, CUPO-REAL).

    El único tope es MAX_GLOBAL (lo miran `lanzables` y el lanzador). Ni PR
    abierto (PM-SIGUE-CON-PR, 2026-11-20) ni dev corriendo ocupan: con el PR
    en revisión se congela la línea, no el trabajo.
    """
    return sorted(pm for pm in mailboxes(root)
                  if pm != "PO" and pm_sessions.managed(pm))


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
    return (today - momento).total_seconds() / umbrales.SEG_POR_MIN


def _edad_fila(celdas: list[str], today: datetime.datetime) -> float | None:
    """Minutos desde Updated (o la fecha en State) de la fila, o None."""
    actual = celdas[6].strip() if len(celdas) > 6 else ""
    minutos = _minutos(actual, today) if actual else None
    if minutos is None:
        m = re.search(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} [+-]\d{4}", _estado(celdas))
        minutos = _minutos(m.group(0), today) if m else None
    return minutos


def _linea_en_main(project: str, branch: str, base: str | None) -> str | None:
    """SHA del main local si el head de la rama ya esta ahi, o None.

    Sin red (sin fetch): si el head es ancestro del main local, el merge ya
    ocurrio; un main local atrasado solo retrasa el aviso, nunca lo inventa.
    Sin trabajo propio (head == base) no hay nada que cerrar.
    """
    if not project or not branch:
        return None
    try:
        head = subprocess.run(["git", "-C", project, "rev-parse", branch],
                              capture_output=True, text=True).stdout.strip()
        if not head or (base and head == base):
            return None
        main = None
        for ref in ("refs/heads/main", "refs/remotes/origin/main"):
            r = subprocess.run(["git", "-C", project, "rev-parse", ref],
                               capture_output=True, text=True)
            if r.returncode == 0 and r.stdout.strip():
                main = r.stdout.strip()
                break
        if not main:
            return None
        viejo = subprocess.run(["git", "-C", project, "merge-base",
                                "--is-ancestor", head, main], capture_output=True)
        return main if viejo.returncode == 0 else None
    except Exception:
        return None


def _oportunidades(root: str, gestion: str, today: datetime.datetime, db, estado: dict,
                   filas: list, previo: dict, lanz: list[dict] | None = None,
                   cupo: tuple[str, str] = ("", "")) -> tuple[list[str], list[str]]:
    """Lista de oportunidades para el PO (PO-PROACTIVO):

    1. lanzables: los de `motivo` None segun la funcion unica `lanzables()`;
       sin `## Files` se lista como «sin archivos declarados», no como lanzable.
    2. cierres pendientes: linea abierta con su head ya en main.
    3. esperas quietas mas alla de po_espera_min: fila reported, PR registrado
       (mtime del recibo), y plazo vencido = vigilancia que ya aviso a PO y a
       claude en corridas ANTERIORES (`previo`) y sigue igual.
    4. trabas: pending cuya dependencia murio (todas sus filas en estado
       terminal sin estar cerrada: no se va a entregar nunca).
    Un solo [oportunidades] al PO por item; solo si la firma cambia, nada si esta vacia.
    """
    umbral_espera = umbrales.leer(root)["po_espera_min"]
    por_ticket, cerrados = _lanzables_y_oportunidades_datos(filas)
    abiertas = _entregas_abiertas(root)
    from pr_watch import oportunidades_lineas_quietas  # import diferido: pr_watch importa inbox
    items_q, flags_q = oportunidades_lineas_quietas(
        root, today, db, _decisiones_pendientes(root, _corte_arranque(estado, today)))
    if lanz is None:
        lanz = lanzables(gestion)
    items: list[tuple[str, str]] = []  # (linea del mensaje, etiqueta corta)

    for item in lanz:
        t, pm, motivo = item["ticket"], item["pm"], item["motivo"]
        if motivo not in (None, "sin archivos declarados"):
            continue  # los bloqueos los reporta el aviso de cupo, con su motivo
        epic = por_ticket[t][0][0]
        if motivo is None:
            items.append(
                (f"lanzable: {t} ({epic}, {', '.join(item['files'])}). "
                 f"Comando: python3 scripts/inbox.py lanzar {root} --pm {pm} --ticket {t} "
                 f"--prompt <ruta-al-prompt> --repo <repo>", t))
        else:
            items.append(
                (f"sin archivos declarados: {t} ({epic}) no trae `## Files`, no es lanzable. "
                 f"Accion: declara sus archivos en epic-*/tickets/{t}.md o muevelo a dropped: "
                 f"python3 scripts/status.py marcar {gestion} {t} dropped --nota <porque>", t))

    for ln in _lineas_abiertas(root):
        sha_main = _linea_en_main(ln.get("project") or "", ln.get("branch") or "",
                                  ln.get("base"))
        if not sha_main:
            continue
        nombre = ln.get("linea") or ln.get("branch")
        items.append(
            (f"cierre pendiente: la linea {nombre} ({ln.get('pm') or '?'}) ya esta en main "
             f"({sha_main[:12]}). Comando: python3 scripts/dev_worktree.py cerrar {root} "
             f"--linea {nombre} --integrado {sha_main} --sincronizar", str(nombre)))

    ahora = today.timestamp()
    for t in sorted({t for t, cs in por_ticket.items()
                      if any(_empieza(_estado(c), "reported") for _, c in cs)}):
        epic, celdas = por_ticket[t][0]
        minutos = _edad_fila(celdas, today)
        if minutos is None or minutos <= umbral_espera:
            continue
        items.append(
            (f"espera: {t} ({epic}) reported hace {minutos:.0f} min: {_estado(celdas)}. "
             f"Accion: revisalo en STATUS y cierralo o devuelvelo", t))

    for pid, path, datos, _pm, ticket in abiertas:
        if "pr" not in datos:
            continue
        try:
            quieto = (ahora - os.path.getmtime(path)) / umbrales.SEG_POR_MIN
        except OSError:
            continue
        if quieto <= umbral_espera: continue
        items.append(
            (f"espera: PR #{datos['pr']} ({ticket or pid}) registrado hace {quieto:.0f} min "
             f"sin merge. Accion: avisa a claude para que revise y mergee "
             f"(el PO no mergea)", f"PR #{datos['pr']}"))

    items.extend(items_q)

    vistos = estado.get("vigilancia")
    if isinstance(vistos, dict):
        actuales = {ticket: (epic, "|".join(celdas)) for epic, ticket, celdas in filas}
        for ticket, reg in sorted(vistos.items()):
            if not isinstance(reg, dict) or not previo.get(ticket, (False, False)) == (True, True):
                continue
            actual = actuales.get(ticket)
            if actual is None or actual[1] != reg.get("hash"):
                continue
            quieto = (ahora - reg["visto"]) / umbrales.SEG_POR_MIN
            items.append(
                (f"plazo vencido: {ticket} ({actual[0]}) quieto hace {quieto:.0f} min pese a los "
                 f"avisos a PO y claude. Accion: interven a mano (reasigna o cierra el ticket)",
                 ticket))

    for item in lanz:
        t = item["ticket"]
        epic, celdas = por_ticket[t][0]
        for d in _deps_fila(celdas, t):
            if d not in por_ticket or d in cerrados:
                continue
            estados = sorted({_estado(c).strip() for _, c in por_ticket[d]})
            if not all(_empieza(e, *OPO_TERMINAL) for e in estados):
                continue
            items.append(
                (f"traba: {t} ({epic}) espera a {d} ({', '.join(estados)}), que no se va a "
                 f"entregar. Accion: saca la dependencia o mueve {t} a dropped: "
                 f"python3 scripts/status.py marcar {gestion} {t} dropped --nota <porque>",
                 f"{t}<-{d}"))

    if not items:
        lineas = ["oportunidades: ninguna"]
    else:
        lineas = [f"oportunidad: {texto}" for texto, _ in items]
    flags: list[str] = list(flags_q)
    opo = estado.setdefault("oportunidades", {})
    if not isinstance(opo, dict):
        opo = estado["oportunidades"] = {}
    if items:
        firma = "\n".join(clave for _, clave in items)
        if cupo[1]:
            firma += "\ncupo:" + cupo[1]
        if opo.get("firma") != firma:
            detalle = " · ".join(texto for texto, _ in items)
            if cupo[0]:
                detalle += f" · cupo ocioso: {cupo[0]}"
            send(root, "PO", "check", f"[oportunidades] ({len(items)}): {detalle}")
            opo["firma"] = firma
            flags.append(f"PO: [oportunidades] {len(items)} items "
                         f"({', '.join(etiqueta for _, etiqueta in items)})")
    else:
        opo.pop("firma", None)
    return lineas, flags


def _corte_arranque(estado: dict, today: datetime.datetime) -> datetime.datetime:
    """R5 (fix 1): el corte es el momento de la primera corrida, guardado
    como estado (`corte_arranque` en `.check-estado.json`). Sin estado previo
    la primera corrida lo fija a su propio momento: todo lo previo queda bajo
    el corte y la primera no escala nada. Valor ilegible: se refija a hoy."""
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


def _decisiones_pendientes(root: str, corte: datetime.datetime) -> list[tuple[str, Message]]:
    """Pendientes: [decisión-dueño]/[bloqueo] (R3) sin cita de respuesta.

    Cita «PM-a M-1» o ID en buzón propio/del remitente (R4 fix 1); posterior
    por fila en el buzón, fecha estricta entre buzones. [respuesta] que cite
    M-X responde desde cualquier remitente, pero exige la misma cita de
    buzón (R2): ID pelado en otro buzón no responde (M-605). Solo desde el corte (R5 fix 1), de
    PM/PO (`managed`, R5 fix 2); el sistema no responde salvo [respuesta].
    AVISOS-VIEJOS: la etiqueta es el prefijo (`etiqueta`); un pendiente que
    cita una PR mergeada en el registro local se da por resuelto.
    """
    todas: list[tuple[str, Message]] = [(pm, m) for pm in mailboxes(root)
                                        for m in messages(root, pm)]
    orden = {(pm, m.id): i for i, (pm, m) in enumerate(todas)}
    mergeadas = _prs_mergeadas(root)
    exigentes = [(pm, m) for pm, m in todas
                 if m.sender not in SISTEMA
                 and etiqueta(m) is not None
                 and pm_sessions.managed(m.sender)
                 and _desde_corte(m, corte)
                 and not _cita_pr_mergeada(m.text, mergeadas)]
    pendientes = []
    for pm, m in exigentes:
        pat_id = re.compile(r"\b" + re.escape(m.id) + r"\b")
        pat_buzon_id = re.compile(r"\b" + re.escape(pm) + r"\s+" + re.escape(m.id) + r"\b")
        respondida = any(
            (pm2, m2) != (pm, m) and pat_id.search(m2.text)
            and (pat_buzon_id.search(m2.text) or pm2 in (pm, m.sender)) and (
                re.match(r"\[respuesta\](?:\s|$)", m2.text, re.I)
                and (orden[(pm2, m2.id)] > orden[(pm, m.id)] if pm2 == pm
                     else _fecha_estricta(m2, m))
                or m2.sender not in SISTEMA
                and _posterior(pm2, m2, pm, m, orden))
            for pm2, m2 in todas)
        if not respondida:
            pendientes.append((pm, m))
    return pendientes


def diagnostico(root: str, today: datetime.datetime | None = None,
                db_path: str | None = None) -> tuple[list[str], list[str]]:
    """Diagnostico EJEC-DP para `check`: por buzon (ultimo wake, actividad de
    sesion, sin-leer con conteo de wakes, veredicto) + vigilancia STOP/reported
    + alerta de enjambre ocioso + oportunidades para el PO + mensajes que exigen
    respuesta ([decisión-dueño] o [bloqueo] de un PM o el PO, leídos o no) con
    antigüedad. Pasados dp_po_claude_min (60) sin respuesta, los pendientes van
    al asistente en UN solo resumen por corrida (detalle en `al_dueno.escala`).
    Las [al-dueño] sin [decisión-dueño] van al asistente pasados al_dueno_min
    (10), un aviso por mensaje (detalle en `al_dueno.alarma`). El corte es el
    de la primera corrida, guardado: la primera no escala nada previo.
    Envía [bloqueo]/[aviso] al PO (y al asistente) sin duplicar nivel;
    retorna (lineas, flags)."""
    today = today or datetime.datetime.now().astimezone()
    lineas: list[str] = []
    flags: list[str] = []
    db = _db_lectura(db_path)
    try:
        estado = _cargar_estado(root)
        corte = _corte_arranque(estado, today)
        wakes = _lineas_wakes(root)
        pendientes = _decisiones_pendientes(root, corte)
        for pm in mailboxes(root):
            noleidos = [m for m in messages(root, pm) if m.unread]
            linea, flag = _diagnostico_buzon(root, pm, noleidos, wakes,
                                             _sesion_registrada(root, pm), db, today,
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
        filas = _filas_status(gestion)
        previo = {t: (bool(r.get("po")), bool(r.get("claude")))
                  for t, r in ((estado.get("vigilancia") or {}).items())
                  if isinstance(r, dict)}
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
    for pm in mailboxes(root):
        seen = set()
        for m in messages(root, pm):
            if m.id in seen:
                flags.append(f"{pm}: {m.id} repeats")
            seen.add(m.id)
            if not m.unread:
                continue
            age = age_hours(m.sent, today)
            if age is None:
                flags.append(f"{pm}: {m.id} has an unreadable date {m.sent!r}")
            elif age > max_hours:
                flags.append(f"{pm}: {m.id} from {m.sender} unread for {age:.0f} h")
    return flags


def _kick(root: str) -> None:
    """EJEC-P3: dispara el barrido desde check/lanzar, sin Programador de tareas (D-15)."""
    if not any(e.get("project") for e in launch_records(root)):
        return  # sin repo conocido, nada que barrer
    wake = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                         "..", "adapters", "opencode", "wake.py"))
    subprocess.Popen([sys.executable, wake, "--sweep-kick", root],
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL, start_new_session=(os.name == "posix"))


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("send", help="write a message to another PM's mailbox")
    s.add_argument("root")
    s.add_argument("--to", required=True)
    s.add_argument("--from", dest="sender", required=True)
    s.add_argument("text", nargs="?")
    s.add_argument("--msg", default=None,
                   help="alias del texto posicional (error si viene con texto o sin texto)")
    r = sub.add_parser("read", help="print a PM's unread messages")
    r.add_argument("root")
    r.add_argument("pm")
    a = sub.add_parser("ack", help="mark messages read, after acting on them")
    a.add_argument("root")
    a.add_argument("pm")
    a.add_argument("ids", nargs="+")
    p = sub.add_parser("pending", help="la línea del buzón propio con no leídos, o nada")
    p.add_argument("root")
    p.add_argument("--titulo", "--buzon", dest="titulo", default=None,
                   help="título de la sesión (el buzón solo si lo nombra exacto)")
    p.add_argument("--sesion", default=None,
                   help="id de sesión de opencode (el último buzón que esa sesión leyó)")
    rl = sub.add_parser("relevada", help="si una sesión PM/PO fue reemplazada: vigente, relevada o ajena")
    rl.add_argument("root")
    rl.add_argument("--sesion", required=True, help="id de sesión a evaluar")
    rl.add_argument("--db", default=None, help="base opencode (por defecto, OPENCODE_DB)")
    c = sub.add_parser("check", help="flag messages unread for too long")
    c.add_argument("root")
    c.add_argument("--max-hours", type=float, default=4)
    c.add_argument("--sin-barrido", action="store_true",
                   help="no dispara el barrido (lo usa `wake.py --sweep`)")
    h = sub.add_parser("hook", help="for a Claude Code hook: prints `pending`, never fails")
    h.add_argument("root")
    g = sub.add_parser("registrar", help="da de alta la sesion de este buzon en su harness")
    g.add_argument("root")
    g.add_argument("buzon")
    g.add_argument("--harness", required=True,
                   help="nombre del adapter (p. ej. claude); opencode no vale aqui: usa su alta propia --pm")
    g.add_argument("--sesion", required=True, help="id de sesion en ese harness")
    lz = sub.add_parser("lanzar", help="encola un dev para el lanzador del servicio")
    lz.add_argument("root")
    lz.add_argument("--pm", required=True, help="PM dueño, ej. PM-ui")
    lz.add_argument("--ticket", required=True, help="id del ticket, ej. CAL-25")
    lz.add_argument("--prompt", required=True, help="ruta al prompt del dev")
    lz.add_argument("--from", dest="sender", default=None, help="quien pide el lanzamiento (por defecto, el PM)")
    lz.add_argument("--repo", dest="project", help="repositorio de aplicación (por defecto, repo del directorio actual)")
    lz.add_argument("--linea", help="rama pm/<línea>; por defecto, la línea abierta del PM (se abre si no tiene)")
    lz.add_argument("--harness", help="nombre del adapter (p. ej. opencode); por defecto, el del servicio")
    lz.add_argument("--retry", action="store_true", help="devolución explícita del PM tras revisar una entrega; no salta pedidos activos o inciertos")
    args = ap.parse_args(argv)

    try:
        if args.cmd not in ("lanzar", "hook"):  # lanzar has its own check; a hook never fails
            args.root = mailbox_arg(args.root, create=args.cmd == "send")
        if args.cmd == "lanzar":
            print(lanzar(args.root, args.pm, args.ticket, args.prompt, args.sender, retry=args.retry, project=args.project, linea=args.linea, harness=args.harness))
            _kick(args.root)
            return 0
        elif args.cmd == "send":
            if (args.msg is None) == (args.text is None):
                raise ValueError("send necesita el texto posicional o --msg, no ambos ni ninguno")
            if args.to.startswith("dev-") and not _dev_buzon_vivo(args.root, args.to):
                raise ValueError("dev terminado: usa inbox.py lanzar")
            print(send(args.root, args.to, args.sender,
                       args.msg if args.msg is not None else args.text))
        elif args.cmd == "read":
            print(read(args.root, args.pm))
        elif args.cmd == "ack":
            missing = ack(args.root, args.pm, args.ids)
            if missing:
                print(f"not found: {' '.join(missing)}", file=sys.stderr)
                return 2
            print("ok")
        elif args.cmd == "check":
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
            out = pending(args.root, buzon_propio(args.root, titulo=args.titulo, sesion=args.sesion))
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
                json.load(sys.stdin)
            except ValueError:
                pass
            try:
                buzon = buzon_propio(args.root)  # hook de Claude Code: solo la variable de entorno
                out = pending(mailbox_arg(args.root), buzon) if buzon else ""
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
