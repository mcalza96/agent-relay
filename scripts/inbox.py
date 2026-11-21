#!/usr/bin/env python3
"""One mailbox per PM, so PMs can tell each other what they need to know (see references/inbox.md).

    inbox.py send inbox/ --to PM-ui --from PM-ui-2 "SIM-26 closed in 53577e73: SIM-29 is unblocked"
    inbox.py read inbox/ PM-ui           the unread messages of PM-ui, in full
    inbox.py ack inbox/ PM-ui M-3 M-4    mark them read, after acting on them
    inbox.py pending inbox/ --titulo PM-ui --sesion <id>  la línea de ese buzón si tiene no leídos, o nada
    inbox.py check inbox/ --max-hours 4  flag messages unread for longer than that
    inbox.py esperar inbox/ --pm PM-ui --id M-1 M-2 --disparador "..."
        declara qué espera el PM y su disparador concreto (toda espera nombra
        su disparador; «esperar al próximo wake» sin disparador se rechaza)
    inbox.py espera-cumplida inbox/ --pm PM-ui
        disparador cumplido: avisa al PM con los IDs esperados y limpia
    inbox.py hook inbox/ < event.json    for a Claude Code hook: `pending`, never fails

Each mailbox is inbox/<PM>.md, named like the `TO:` of that PM's prompts. A message is one row:

    | M-3 | PM-ui-2 | 2026-10-30 00:40 -0300 | SIM-26 closed in 53577e73 | unread |

The last cell is `unread` until the addressee runs `ack`, which writes the time it was read. A
message is a pointer plus one or two sentences: anything longer goes in a file the message names.

`pending` is what a runtime hook injects into every PM turn, so an unread message can't go
unnoticed; `ack` is the proof it was read, and `check` catches the mailbox nobody opens.

Exit code: 0 if nothing was flagged, 1 if `check` flagged something, 2 on usage errors.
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

import pm_sessions
import umbrales
from dw.congela import exigir_descongelado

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
# R5 (rework claude M-679, fix 2): remitentes del sistema. Sus [bloqueo]
# (wake avisa «[bloqueo] PM-x M-N sin leer», barrido/lanzador/check también
# emiten) nunca exigen respuesta ni responden: no se escala la escalada.
SISTEMA = frozenset({"check", "wake", "barrido", "lanzador"})

ESPERAS = ".esperas.json"  # espera declarada por buzon: {pm: {ids, disparador, declarada}}
# Regla escrita (CUELLOS 2026-11-20): toda espera nombra su disparador;
# «esperar al próximo wake» sin disparador sigue siendo ATASCO.
SIN_DISPARADOR_RE = re.compile(r"^\s*(al|el)?\s*pr[oó]ximo\s+wake\s*$", re.IGNORECASE)
# La escalada de wake al PO: «[bloqueo] <buzon> <M-id> ...» (sender wake).
ESCALA_WAKE_RE = re.compile(r"^\s*\[bloqueo\]\s+(\S+)\s+(M-\d+)\b", re.IGNORECASE)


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
    if not NAME.match(sender):
        raise ValueError(f"bad sender {sender!r}")
    if sender == "wake":
        # ESPERA-DECLARADA: la escalada de wake («[bloqueo] <buzon> <M-id>»
        # al PO) respeta la espera declarada pendiente: cubierto no se escala
        # como bloqueo mientras su disparador sigue pendiente.
        esc = ESCALA_WAKE_RE.match(text)
        if esc and espera_cubre(root, esc.group(1), esc.group(2)):
            trig = (espera_de(root, esc.group(1)) or {}).get("disparador", "?")
            raise ValueError(f"espera declarada pendiente: {esc.group(1)} {esc.group(2)} "
                             f"(disparador: {trig}): wake no escala bloqueo")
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
    # ESCALA-DUENO: [decisión-dueño] se entrega SIEMPRE en el buzón de claude,
    # venga de quien venga (además del destinatario pedido).
    if DECISION_RE.search(text) and to != "claude" and sender != "claude":
        send(root, "claude", sender, text, when)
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
    # El lanzador solo observa <buzón>/.lanzar/: un pedido encolado en otra carpeta queda varado
    # sin error (2026-11-04: 6 pedidos en <proyecto>/.lanzar/ porque el PM pasó la raíz del
    # proyecto). Una raíz que no existe o que contiene un inbox/ no es el buzón.
    # Gestion-aware: detecta tanto inbox/ como gestion/inbox cuando gestion está configurado.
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
    # un ticket no se encola dos veces mientras haya uno en cola,
    # ya tomado (.claim) o con dev vivo (log + DB busy). Segundo intento se rechaza.
    with launch_lock(root):
        # 1) en cola o reclamado (.json y .json.claim)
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
DEP_RE = re.compile(r"\b[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+\b")  # IDs en Depends on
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
    None si no hay tope superado (el wake entrega normal)."""
    noleidos = [m for m in messages(root, pm) if m.unread]
    if not noleidos:
        return None
    conteos = _conteo_wakes(root, pm, [m.id for m in noleidos])
    if not any(n > _tope_reenvios(root) for n in conteos.values()):
        return None
    ids = ", ".join(m.id for m in noleidos)
    return f"tienes {len(noleidos)} pendientes: {ids}, haz ack"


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
    repetidos = [mid for mid, n in conteos.items()
                 if n >= u["dp_atasco_wakes"] and not espera_cubre(root, pm, mid)]
    topados = [mid for mid, n in conteos.items()
               if n > u["dp_tope_reenvios"] and not espera_cubre(root, pm, mid)]
    cubiertos = sorted(mid for mid in conteos if espera_cubre(root, pm, mid))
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
    elif cubiertos:
        # ESPERA-DECLARADA: lo cubierto por una espera pendiente no es ATASCO.
        trig = (espera_de(root, pm) or {}).get("disparador", "?")
        veredicto = (f"espera declarada: {', '.join(cubiertos)} "
                     f"(disparador: {trig})")
        flag = None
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


def _leer_esperas(root: str) -> dict:
    try:
        with open(os.path.join(root, ESPERAS), encoding="utf-8") as f:
            datos = json.load(f)
            return datos if isinstance(datos, dict) else {}
    except (OSError, ValueError):
        return {}


def declarar_espera(root: str, pm: str, ids: list[str], disparador: str,
                    when: str | None = None) -> dict:
    """El PM declara qué M-ids espera y su disparador concreto.

    Regla escrita (CUELLOS 2026-11-20): toda espera nombra su disparador;
    «esperar al próximo wake» sin disparador sigue siendo ATASCO (se rechaza
    aquí). Mientras sigue pendiente, `check` no la marca ATASCO y `wake` no
    la escala como bloqueo; cumplido el disparador, `cumplir_espera` avisa al
    PM con los IDs esperados. Reemplaza la declaración previa de ese buzón.
    """
    if not NAME.match(pm):
        raise ValueError(f"bad mailbox name {pm!r}: use the PM's name, e.g. PM-ui")
    ids = list(dict.fromkeys(ids))
    if not ids or any(not re.fullmatch(r"M-\d+", i) for i in ids):
        raise ValueError("la espera declara qué M-ids espera, ej. M-1 M-2")
    trig = (disparador or "").strip()
    if not trig or SIN_DISPARADOR_RE.match(trig):
        raise ValueError("toda espera nombra su disparador concreto: "
                         "«esperar al próximo wake» sin disparador sigue siendo ATASCO")
    datos = _leer_esperas(root)
    datos[pm] = {"ids": ids, "disparador": trig, "declarada": when or now()}
    write_request(os.path.join(root, ESPERAS), datos)
    return datos[pm]


def esperas(root: str) -> dict:
    """Todas las esperas declaradas pendientes, por buzón."""
    datos = _leer_esperas(root)
    return {pm: v for pm, v in datos.items() if isinstance(v, dict)}


def espera_de(root: str, pm: str) -> dict | None:
    """La espera declarada pendiente de ese buzón, o None."""
    reg = _leer_esperas(root).get(pm)
    return reg if isinstance(reg, dict) else None


def espera_cubre(root: str, pm: str, mid: str) -> bool:
    """Si el buzón tiene espera declarada pendiente que nombra ese M-id.

    Lo que `check` (diagnóstico) y `wake` (escalada de [bloqueo]) leen para
    respetar la espera: lo cubierto no es ATASCO ni se escala.
    """
    reg = espera_de(root, pm)
    return bool(reg) and mid in (reg.get("ids") or [])


def cumplir_espera(root: str, pm: str, when: str | None = None) -> str:
    """Disparador cumplido: avisa al PM con los IDs esperados y limpia.

    El aviso ([aviso]) despierta al PM por la maquinaria normal de wake; el
    PM actúa sobre lo esperado y hace `ack`. Sin espera pendiente: error.
    """
    reg = espera_de(root, pm)
    if not reg:
        raise ValueError(f"{pm}: sin espera declarada pendiente")
    mid = send(root, pm, "check",
               f"[aviso] espera cumplida ({reg.get('disparador', '?')}): "
               f"lo esperado ({', '.join(reg.get('ids') or [])}) ya puede atenderse",
               when)
    datos = _leer_esperas(root)
    datos.pop(pm, None)
    write_request(os.path.join(root, ESPERAS), datos)
    return mid


def _vigilancia(root: str, gestion: str, today: datetime.datetime, estado: dict,
                filas: list[tuple[str, str, list[str]]]) -> tuple[list[str], list[str]]:
    """STOP/`reported` quietos: a 30 min [bloqueo] SOLO al PO, a 60 min tambien
    a claude. Sin duplicar avisos del mismo nivel (registro en estado).
    Umbrales desde UMBRALES-UNICO (umbrales.leer)."""
    u = umbrales.leer(root)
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
            send(root, "claude", "check",
                 f"[bloqueo] {ticket} ({epic}) quieto hace {quieto:.0f} min (ya avisado al PO): "
                 f"{motivo} Revisa su STATUS o reasígnalo.")
            reg["claude"] = True
            flags.append(f"claude: [bloqueo] {ticket} ({epic}) quieto hace {quieto:.0f} min")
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


def _archivos_ticket(gestion: str, ticket: str) -> tuple[bool, set[str]]:
    """(encontrado, rutas en backticks de la seccion Files del ticket).

    Sin archivos declarados = conjunto vacio (no se adivina). NO se infiere nada
    de la prosa: solo backticks con `/` dentro de `## Files`.
    """
    rutas = sorted(glob.glob(os.path.join(gestion, "epic-*", "tickets", ticket + ".md")))
    if not rutas:
        return False, set()
    try:
        with open(rutas[0], encoding="utf-8") as f:
            texto = f.read()
    except OSError:
        return False, set()
    dentro, archivos = False, set()
    for linea in texto.splitlines():
        if re.match(r"##\s+Files\b", linea):
            dentro = True
            continue
        if dentro and re.match(r"##\s+", linea):
            break
        if dentro:
            for m in re.findall(r"`([^`]+)`", linea):
                if "/" in m:
                    archivos.add(m.strip())
    return True, archivos


def _lanzables_y_oportunidades_datos(filas: list[tuple[str, str, list[str]]]):
    """Mapa comun de tickets: por_ticket + cerrados (todas sus filas closed)."""
    por_ticket: dict[str, list] = {}
    for epic, ticket, celdas in filas:
        por_ticket.setdefault(ticket, []).append((epic, celdas))
    cerrados = {t for t, cs in por_ticket.items()
                if all(_empieza(_estado(c), "closed") for _, c in cs)}
    return por_ticket, cerrados


# --- PO-PROACTIVO: lista de oportunidades para el PO, todo en `check` ---
#
# En cada barrido `diagnostico` calcula una lista de oportunidades y despierta
# al PO con ella ([oportunidades], una linea por item con comando o accion),
# solo cuando la lista cambia (firma en `.check-estado.json`, como el enjambre)
# y nada cuando esta vacia. Sin mecanismo nuevo: reusa `_archivos_ticket`,
# los recibos `.lanzar/*.delivery`, las lineas `.lineas/*.json` y la
# vigilancia. Umbrales desde UMBRALES-UNICO (umbrales.leer).
OPO_TERMINAL = ("closed", "dropped", "descartado", "fusionado")


def _pm_de_lane(lane: str, pms: list[str]) -> str | None:
    """Buzon dueno de la lane (celda Lane del STATUS), o None.

    La lane es `pm/<linea>` (asi la escribe el tablero) y el buzon `PM-...`:
    `pm/ejecutable` es de `PM-ejecutable`. Sin `pm/` no se adivina: solo vale
    si nombra un buzon tal cual. Comparacion insensible a mayusculas.
    """
    token = re.split(r"[\s(]", (lane or "").strip(), maxsplit=1)[0]
    m = re.match(r"(?i)pm[/-](.+)", token)
    candidatos = [f"PM-{m.group(1)}"] if m else [token]
    bajos = {p.lower(): p for p in pms}
    for cand in candidatos:
        if cand.lower() in bajos:
            return bajos[cand.lower()]
    return None


def _entregas_abiertas(root: str) -> list[tuple[str, str, dict, str | None, str | None]]:
    """(id, ruta, recibo, pm, ticket) de cada `.lanzar/*.delivery` no final.

    Final = closed, superseded o descartado (un PR registrado vive en un
    recibo delivered: sin PR registrado no hay entrega abierta con pr).
    El pm sale del lanzamiento (`.lanzar/log` por id) o, sin el, de la linea
    del recibo; el ticket sale del lanzamiento.
    """
    try:
        registros = {e.get("id"): e for e in launch_records(root)}
    except Exception:
        registros = {}
    duenas: dict[str, str] = {}
    try:
        rutas = sorted(glob.glob(os.path.join(root, ".lineas", "*.json")))
    except OSError:
        rutas = []
    for path in rutas:
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if (isinstance(datos, dict) and datos.get("status", "open") == "open"
                and datos.get("linea") and datos.get("pm")):
            duenas[datos["linea"]] = datos["pm"]
    abiertas = []
    for path in sorted(glob.glob(os.path.join(root, ".lanzar", "*.delivery"))):
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if datos.get("status") in ("closed", "superseded", "descartado"):
            continue
        pid = os.path.basename(path)[:-len(".delivery")]
        entry = registros.get(datos.get("id", pid)) or {}
        pm = entry.get("pm") or duenas.get(datos.get("linea"))
        abiertas.append((datos.get("id", pid), path, datos, pm,
                         entry.get("ticket")))
    return abiertas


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


def _archivos_pr_por_pm(gestion: str, abiertas: list) -> dict[str, set[str]]:
    """Archivos de los tickets con PR registrado, por PM dueno.

    Sirve para el choque de lanzables: un ticket pendiente que toque un
    archivo del PR abierto de su linea no es lanzable mientras el PR siga
    abierto (se congela la linea, no el trabajo).
    """
    por_pm: dict[str, set[str]] = {}
    for _pid, _path, datos, pm, ticket in abiertas:
        if "pr" not in datos or not pm or not ticket:
            continue
        por_pm.setdefault(pm, set()).update(_archivos_ticket(gestion, ticket)[1])
    return por_pm


def _pms_libres(root: str, db) -> list[str]:
    """PMs que pueden lanzar: solo bloquea tener un dev corriendo.

    Un PR abierto o registrado ya no cuenta como ocupacion (dueno
    2026-11-20): con el PR en revision se congela la linea, no el trabajo.
    """
    ocupados = set(_devs_corriendo(root, db))
    return sorted(pm for pm in mailboxes(root)
                  if pm != "PO" and pm_sessions.managed(pm) and pm not in ocupados)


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


def _head_en_main(project: str, head: str) -> str | None:
    """SHA del main local si `head` ya esta ahi, o None.

    Sin red (sin fetch): si el head es ancestro del main local, el merge ya
    ocurrio; un main local atrasado solo retrasa el aviso, nunca lo inventa.
    """
    if not project or not head:
        return None
    try:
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
    except Exception:
        return None
    return _head_en_main(project, head)


def _oportunidades(root: str, gestion: str, today: datetime.datetime, db, estado: dict,
                   filas: list[tuple[str, str, list[str]]],
                   previo: dict[str, tuple[bool, bool]]) -> tuple[list[str], list[str]]:
    """Lista de oportunidades para el PO (PO-PROACTIVO):

    1. lanzables: pending de su lane sin choque en archivos con nada en curso
       (`_archivos_ticket`) ni con el PR abierto de su linea
       (`_archivos_pr_por_pm`), con un PM dueno libre (linea libre = sin dev
       corriendo; un PR abierto o registrado ya no ocupa). Sin `## Files` se
       lista como «sin archivos declarados», no como lanzable.
    2. cierres pendientes: linea abierta con su head ya en main.
    3. esperas quietas mas alla de po_espera_min: fila reported, PR registrado
       (mtime del recibo), y plazo vencido = vigilancia que ya aviso a PO y a
       claude en corridas ANTERIORES (`previo`) y sigue igual.
    4. trabas: pending cuya dependencia murio (todas sus filas en estado
       terminal sin estar cerrada: no se va a entregar nunca).

    Un solo mensaje [oportunidades] al PO, una linea por item con comando o
    accion; solo si la lista cambia (firma), nada si esta vacia.
    """
    umbral_espera = umbrales.leer(root)["po_espera_min"]
    por_ticket, cerrados = _lanzables_y_oportunidades_datos(filas)
    archivos_curso: set[str] = set()
    for t, cs in por_ticket.items():
        if any(_empieza(_estado(c), "in progress") for _, c in cs):
            archivos_curso |= _archivos_ticket(gestion, t)[1]
    abiertas = _entregas_abiertas(root)
    libres = _pms_libres(root, db)
    archivos_pr = _archivos_pr_por_pm(gestion, abiertas)
    items: list[tuple[str, str]] = []  # (linea del mensaje, etiqueta corta)

    pendientes = sorted({t for t, cs in por_ticket.items()
                         if any(_empieza(_estado(c), "open", "pending") for _, c in cs)})
    for t in pendientes:
        epic, celdas = por_ticket[t][0]
        pm = _pm_de_lane(celdas[1] if len(celdas) > 1 else "", libres)
        if pm is None:
            continue
        deps = [d for d in DEP_RE.findall(celdas[2] if len(celdas) > 2 else "") if d != t]
        if any(d not in cerrados for d in deps):
            continue
        _, archivos = _archivos_ticket(gestion, t)
        if archivos & archivos_curso:
            continue
        if archivos & archivos_pr.get(pm, set()):
            continue
        if archivos:
            items.append(
                (f"lanzable: {t} ({epic}, {', '.join(sorted(archivos))}). "
                 f"Comando: python3 scripts/inbox.py lanzar {root} --pm {pm} --ticket {t} "
                 f"--prompt <ruta-al-prompt> --repo <repo>", t))
        else:
            items.append(
                (f"sin archivos declarados: {t} ({epic}) no trae `## Files`, no es lanzable. "
                 f"Accion: declara sus archivos en epic-*/tickets/{t}.md o muevelo a dropped: "
                 f"python3 scripts/status.py marcar {gestion} {t} dropped --nota <porque>", t))

    cerradas: set[str] = set()
    for ln in _lineas_abiertas(root):
        sha_main = _linea_en_main(ln.get("project") or "", ln.get("branch") or "",
                                  ln.get("base"))
        if not sha_main:
            continue
        nombre = ln.get("linea") or ln.get("branch")
        cerradas.add(str(nombre))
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

    for pid, path, datos, pm, ticket in abiertas:
        if "pr" not in datos:
            continue
        try:
            quieto = (ahora - os.path.getmtime(path)) / umbrales.SEG_POR_MIN
        except OSError:
            continue
        if quieto <= umbral_espera:
            continue
        sha_main = _head_en_main(datos.get("project") or "", datos.get("pr_head") or "")
        if sha_main is not None:
            nombre = datos.get("linea")
            if nombre and str(nombre) in cerradas:
                continue
            if nombre:
                items.append(
                    (f"cierre pendiente: la linea {nombre} ({pm or '?'}) ya esta en main "
                     f"({sha_main[:12]}). Comando: python3 scripts/dev_worktree.py cerrar {root} "
                     f"--linea {nombre} --integrado {sha_main} --sincronizar", str(nombre)))
            else:
                items.append(
                    (f"cierre pendiente: el pedido {pid} ({ticket or pid}) ya esta en main "
                     f"({sha_main[:12]}). Comando: python3 scripts/dev_worktree.py cerrar {root} "
                     f"--pedido {pid} --integrado {sha_main} --sincronizar", str(pid)))
            continue
        items.append(
            (f"espera: PR #{datos['pr']} ({ticket or pid}) registrado hace {quieto:.0f} min "
             f"sin merge. Accion: avisa a claude para que revise y mergee "
             f"(el PO no mergea)", f"PR #{datos['pr']}"))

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

    for t in pendientes:
        epic, celdas = por_ticket[t][0]
        deps = [d for d in DEP_RE.findall(celdas[2] if len(celdas) > 2 else "") if d != t]
        for d in sorted(set(deps)):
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
    flags: list[str] = []
    opo = estado.setdefault("oportunidades", {})
    if not isinstance(opo, dict):
        opo = estado["oportunidades"] = {}
    if items:
        firma = "\n".join(clave for _, clave in items)
        if opo.get("firma") != firma:
            detalle = " · ".join(texto for texto, _ in items)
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
    """M-629 (R4, fix 1): `m2` es posterior a `m`. Dentro del flujo de un
    buzon manda el orden de llegada; entre buzones (el PO responde en el
    buzon del PM, que se enumera antes que el del PO) manda la fecha: sin
    esto la respuesta canonica nunca seria posterior."""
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


def _decisiones_pendientes(root: str,
                          corte: datetime.datetime) -> list[tuple[str, Message]]:
    """Mensajes que exigen respuesta: [decisión-dueño] o [bloqueo] (R3).

    Esté LEÍDO o no: pendiente hasta respuesta con cita inequívoca (buzón+ID,
    ej. «PM-a M-1», como la imprime `check`), cita del ID en su propio buzón
    o cita del ID pelado en el buzón del remitente (R4 fix 1: el PO responde
    M-597 en el buzón del PM con el número pelado), siempre posterior al
    mensaje. Los M-NNN se repiten entre buzones, así que un número pelado en
    otro buzón no responde (rework claude M-605).
    Cada copia escalada cuenta por su propio buzón+ID hasta que se la responda.
    Solo cuentan los mensajes desde el corte de arranque (R5 fix 1: momento
    de la primera corrida, en estado) y solo los escritos por un PM o el PO
    (R5 fix 2: `pm_sessions.managed`; lo del sistema nunca exige). El sistema
    tampoco responde: un aviso de wake/check con «PM-a M-1» no levanta el
    pendiente real (si no, la escalada se autorrespondería).
    """
    todas: list[tuple[str, Message]] = [(pm, m) for pm in mailboxes(root)
                                        for m in messages(root, pm)
                                        if m.sender not in SISTEMA]
    orden = {(pm, m.id): i for i, (pm, m) in enumerate(todas)}
    exigentes = [(pm, m) for pm, m in todas
                 if (DECISION_RE.search(m.text) or BLOQUEO_RE.search(m.text))
                 and pm_sessions.managed(m.sender)
                 and _desde_corte(m, corte)]
    pendientes = []
    for pm, m in exigentes:
        pat_id = re.compile(r"\b" + re.escape(m.id) + r"\b")
        pat_buzon_id = re.compile(r"\b" + re.escape(pm) + r"\s+" + re.escape(m.id) + r"\b")
        respondida = any(
            (pm2, m2) != (pm, m)
            and (pat_buzon_id.search(m2.text)
                 or (pm2 in (pm, m.sender) and pat_id.search(m2.text)))
            and _posterior(pm2, m2, pm, m, orden)
            for pm2, m2 in todas)
        if not respondida:
            pendientes.append((pm, m))
    return pendientes


def _ya_escalado(root: str, pm: str, m: Message) -> bool:
    """El aviso a claude por este pendiente ya se envió (sin duplicar)."""
    pat = re.compile(r"\b" + re.escape(pm) + r"\s+" + re.escape(m.id) + r"\b")
    return any(x.sender == "check" and "escalar a claude" in x.text and pat.search(x.text)
               for x in messages(root, "claude"))


def diagnostico(root: str, today: datetime.datetime | None = None,
                db_path: str | None = None) -> tuple[list[str], list[str]]:
    """Diagnostico EJEC-DP para `check`: por buzon (ultimo wake, actividad de
    sesion, sin-leer con conteo de wakes, veredicto) + vigilancia STOP/reported
    + alerta de enjambre ocioso + oportunidades para el PO + mensajes que exigen
    respuesta ([decisión-dueño] o [bloqueo] de un PM o el PO, leídos o no) con
    antigüedad. Pasados dp_po_claude_min (60, el umbral que avisa a claude) sin
    respuesta, los pendientes van al buzón de claude en UN solo resumen por
    corrida, con la lista (sin duplicar: cada par buzón+ID ya avisado no se
    reenvía). El corte de arranque es el momento de la primera corrida,
    guardado como estado: la primera no escala nada previo.
    Envía [bloqueo]/[aviso] al PO (y a claude a 60 min) sin duplicar nivel;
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
        umbral_escala = umbrales.leer(root).get("dp_po_claude_min", 60)
        nuevos: list[tuple[str, Message, str, str]] = []
        for pm, m in pendientes:
            age = age_hours(m.sent, today)
            hace = f"hace {age:.0f} h" if age is not None else "fecha ilegible"
            etiqueta = "decisión" if DECISION_RE.search(m.text) else "bloqueo"
            if espera_cubre(root, pm, m.id):
                # ESPERA-DECLARADA: pendiente cubierto por una espera con
                # disparador: ni línea de pendiente, ni flag, ni escalada.
                trig = (espera_de(root, pm) or {}).get("disparador", "?")
                lineas.append(f"espera declarada: {pm} {m.id} de {m.sender} {hace} "
                              f"(disparador: {trig}): {m.text}")
                continue
            lineas.append(f"{etiqueta} pendiente: {pm} {m.id} de {m.sender} {hace}: {m.text}")
            flags.append(f"{pm}: {etiqueta} {m.id} pendiente {hace}")
            if age is not None and age * 60 >= umbral_escala and not _ya_escalado(root, pm, m):
                nuevos.append((pm, m, etiqueta, hace))
        if nuevos:
            # R5 (fix 3): UN resumen por corrida hacia claude, con la lista
            # (cada ítem trae su par buzón+ID: `_ya_escalado` lo reconoce y la
            # segunda corrida no duplica).
            detalle = "; ".join(
                f"{pm} {m.id} ({etiqueta} de {m.sender} {hace}): {m.text}"
                for pm, m, etiqueta, hace in nuevos)
            send(root, "claude", "check",
                 f"[aviso] escalar a claude: {len(nuevos)} pendientes sin respuesta: "
                 f"{detalle}")
            flags.append(f"claude: resumen {len(nuevos)} pendientes escalados")
        gestion = _gestion_de(root)
        if not gestion:
            lineas.append("vigilancia: sin STATUS junto al buzón, solo buzón")
            _guardar_estado(root, estado)  # R5 fix 1: persiste el corte aunque no haya STATUS
            return lineas, flags
        filas = _filas_status(gestion)
        previo = {t: (bool(r.get("po")), bool(r.get("claude")))
                  for t, r in ((estado.get("vigilancia") or {}).items())
                  if isinstance(r, dict)}
        for parte in (_vigilancia(root, gestion, today, estado, filas),
                      _enjambre(root, gestion, today, db, estado, filas),
                      _oportunidades(root, gestion, today, db, estado, filas, previo)):
            lineas.extend(parte[0])
            flags.extend(parte[1])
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
    e = sub.add_parser("esperar", help="declara qué M-ids espera el PM y su disparador concreto")
    e.add_argument("root")
    e.add_argument("--pm", required=True, help="buzón que espera, ej. PM-ui")
    e.add_argument("--id", dest="ids", nargs="+", required=True,
                   help="M-ids esperados, ej. M-1 M-2")
    e.add_argument("--disparador", required=True,
                   help="disparador concreto; «próximo wake» solo no vale")
    ec = sub.add_parser("espera-cumplida",
                        help="disparador cumplido: avisa al PM con lo esperado y limpia")
    ec.add_argument("root")
    ec.add_argument("--pm", required=True, help="buzón en espera, ej. PM-ui")
    h = sub.add_parser("hook", help="for a Claude Code hook: prints `pending`, never fails")
    h.add_argument("root")
    g = sub.add_parser("registrar", help="da de alta la sesion de este buzon en su harness")
    g.add_argument("root")
    g.add_argument("buzon")
    g.add_argument("--harness", required=True,
                   help="el de adapters/<harness>/ (opencode no vale aqui: usa su alta propia --pm)")
    g.add_argument("--sesion", required=True, help="id de sesion en ese harness")
    lz = sub.add_parser("lanzar", help="encola un dev para el lanzador del servicio")
    lz.add_argument("root")
    lz.add_argument("--pm", required=True, help="PM dueño, ej. PM-ui")
    lz.add_argument("--ticket", required=True, help="id del ticket, ej. CAL-25")
    lz.add_argument("--prompt", required=True, help="ruta al prompt del dev")
    lz.add_argument("--from", dest="sender", default=None, help="quien pide el lanzamiento (por defecto, el PM)")
    lz.add_argument("--repo", dest="project", help="repositorio de aplicación (por defecto, repo del directorio actual)")
    lz.add_argument("--linea", help="rama pm/<línea>; por defecto, la línea abierta del PM (se abre si no tiene)")
    lz.add_argument("--harness", help="harness del dev (adapters/<harness>/harness.py); por defecto, el del servicio")
    lz.add_argument("--retry", action="store_true", help="devolución explícita del PM tras revisar una entrega; no salta pedidos activos o inciertos")
    args = ap.parse_args(argv)

    try:
        if args.cmd not in ("lanzar", "hook"):  # lanzar has its own check; a hook never fails
            args.root = mailbox_arg(args.root, create=args.cmd == "send")
        if args.cmd == "lanzar":
            print(lanzar(args.root, args.pm, args.ticket, args.prompt, args.sender, retry=args.retry, project=args.project, linea=args.linea, harness=args.harness))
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
        elif args.cmd == "esperar":
            reg = declarar_espera(args.root, args.pm, args.ids, args.disparador)
            print(f"espera declarada: {args.pm} {', '.join(reg['ids'])} "
                  f"(disparador: {reg['disparador']})")
        elif args.cmd == "espera-cumplida":
            print(cumplir_espera(args.root, args.pm))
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
                print(out)
    except (ValueError, FileNotFoundError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
