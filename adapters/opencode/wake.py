#!/usr/bin/env python3
"""Wake an idle opencode PM when its mailbox gets a message (see references/inbox.md).

    wake.py inbox/ PM-ui         run by the opencode plugin (inbox.js) when a mailbox changes
    wake.py --sweep <repo>       run every few minutes (launchd/cron): nudges idle PMs, and reaps
                                 the repo's stale worktrees and idle agent postgres; reports open PR HEADs to PO
    wake.py --reap <repo>        run every minute by inbox.js: tells each PM that a dev of theirs
                                 finished, unless the dev already wrote to them (avisar_terminados)
    wake.py --pm <inbox> [buzón [--adoptar ID | --repo REPO] [--reemplazar ID]]
    wake.py --activos <repo> [min]  the sessions with real activity in the last min minutes
                                 (default 10): the only evidence that someone is working
    wake.py --instala-barrido <repo>  deja el job launchd del barrido del proyecto (cada 300 s)
    wake.py --cerrar-en-seco <repo>  qué filas reported cerraría el barrido y por qué, sin escribir

--sweep and --reap take only the app repo; the plain form also takes the mailbox folder. From the
repo (a folder with .git) the mailbox
is found with gestion.inbox_root, so a launchd job never hard-codes where the mailbox lives. Why
(2026-11-05): ORDEN-4 moved inbox/ to gestion/inbox/ and the sweep, still pointing at the old
path, recreated inbox/ at the root: nobody woke for an hour and its alarms went unread.

PO and PM mailboxes use their registered OpenCode session. Earlier mailbox reads provide
candidates for adoption. The running service accepts a prompt only for the registered ID.

- No cap on wakes (owner, 2026-11-04: «quita el límite de despertares»). The busy check is what keeps a
  session from being flooded: a busy session gets nothing (one `busy: <sid>` line and out, no wait); when it stops, the next
  pass carries every unread message, including those that arrived while it worked.
- One waker per PM at a time (a lock). It loops while new unread ids keep arriving, and never wakes
  for an id an earlier wake already announced (the log says which): a PM that read a message and
  is waiting on someone is left alone, and acks, which also change the mailbox, wake nobody.
- No session found, a busy session (launch and finish: the retry is left to the next pass,
  owner 2026-11-24), or no unread left: it logs and stops. `inbox.py check` still catches what nobody read.

- A session whose last turn ended in an error (`outcome: failed` in opencode) is reported to the PO's
  mailbox, once per failed turn, and the sweep stops nudging it. Why: on 2026-11-02 two PMs had
  failed every wake for hours (the provider rejected their history with a 400) while the log said
  "woke" and "nudged", and 11 messages sat unread with nobody knowing.

- No mailbox waits on a timer: an idle session wakes at once, whatever the tag. Why (owner,
  2026-11-05, «vamos» to «que le lleguen cuando esté detenido en vez de cada 2 minutos»): a
  120 s debounce kept an idle PO waiting; on 12:31 it sat stopped 79 s with M-1331 unread. It
  replaced D-282's 10-minute hold of avisos, which made PMs' [listo] wait 222 minutes in all on
  2026-11-04. What arrives during a turn is carried by the next pass.

Every decision is one line in inbox/.wakes.log.

The sweep exists because a PM that ends its turn sleeps until a message arrives, even with free
dev slots and launchable tickets. For every PM-* mailbox it nudges the PM's session once per idle
stretch: idle for more than the idle threshold and less than the stale one
(umbrales; older is a retired PM), and its last turn was
not already a nudge, so a PM that answered "nothing to do" is not nudged again until something else
happens in its session.

The sweep then runs `stale_worktrees.py <repo> --reap` on the app repo (DoD 9):
worktrees with no git activity for a day go, saved first as `conserva/wt-<name>` when they hold
work, and agent postgres with no client go down. Each line it prints is logged. Last it archives old read mail and old wake lines. STATUS/focus move only through
manual `scripts/archivar.py <repo> --tableros`, without concurrent editors.
"""
from __future__ import annotations

import argparse
import datetime
from contextlib import closing
import glob
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import archivar  # noqa: E402
import barrido  # noqa: E402
import barrido_lider  # noqa: E402
import costo_fondo  # noqa: E402
import focus  # noqa: E402
import cierre_auto  # noqa: E402
import gestion  # noqa: E402
import inbox  # noqa: E402
import pr_watch  # noqa: E402
import pm_sessions  # noqa: E402
import roles  # noqa: E402
import stale_worktrees  # noqa: E402
import despertar_nucleo as nucleo  # noqa: E402
import umbrales  # noqa: E402
import vigilar  # noqa: E402
import wake_nucleo  # noqa: E402

# Los umbrales de tiempo viven en scripts/umbrales.py (defaults globales) con
# ajuste por proyecto en <gestion>/umbrales.json; aqui solo se leen.
DB = os.environ.get("OPENCODE_DB", os.path.expanduser("~/.local/share/opencode/opencode.db"))

# REAP-COSTO: el reap es incremental por buzón. El cursor y el registro viven en
# <gestion>/.sesiones/, no en el repo, para que un worktree no tenga su propia
# historia. El guard de lectura vive en barrido.py: el puerto opencode carga su
# propia instancia de wake.py y solo comparten ese módulo.
REAP_DIR = ".sesiones"
REAP_JSONL = "reap.jsonl"
REAP_CURSOR = "reap-cursor.json"

# COSTO-FONDO: esquema mínimo del fixture de `scripts/costo_fondo.py medir`.
# Vive en el driver (no en el núcleo) para que scripts/ no nombre el harness.
ESQUEMA_FIXTURE = (
    "create table session_v2 (id text, parent_id text, title text, directory text,"
    " time_archived int, time_busy int, time_idle int, time_created int,"
    " time_updated int);"
    "create table session_message (session_id text, type text, time_created int,"
    " time_updated int, data text);")


def crear_db_fixture(path: str) -> None:
    """Crea el .db vacío del fixture de medición con el esquema mínimo."""
    db = sqlite3.connect(path)
    db.executescript(ESQUEMA_FIXTURE)
    db.commit()
    db.close()

NUDGE_MARK = "Barrido automático"
PAUSE_NUDGE = (NUDGE_MARK + ": la pausa sigue activa ({ticket}) y {pm} es su dueño: lleva {minutes} "
               "min sin actividad. Nadie más puede trabajar hasta que la quites. Avanza el paso "
               "siguiente ahora, o di en una línea qué esperas y de quién.")
NUDGE = (NUDGE_MARK + ": {pm} lleva {minutes} min sin actividad. Relee tu STATUS: si tienes "
         "reportes por verificar, o cupo de devs libre y tickets pending sin dependencia abierta, "
         "avanza ahora. Si todo lo que queda espera al dueño o a otro PM, dilo en una línea: qué "
         "esperas y de quién.")
# El texto del aviso lo pone el nucleo agnostico; el driver opencode lo reusa sin cambios.
TEXT = nucleo.AVISO
# Cada cuánto corre el barrido instalado (BARRIDO-SIN-CHECK, alcance 3): 300 s,
# igual que el job operativo cl.jitdata.<repo>.sweep.

commands = inbox.commands  # el parseo vive en inbox.py; wake lo reusa sin duplicarlo
message_text = inbox.texto_usuario
plain = inbox.plain  # la normalización vive en inbox.py; wake la reusa sin duplicarla

# La identidad se lee aquí, en el adapter: la base es propia de este harness y
# el núcleo solo consume lo que el puerto entrega (sin consultas a la base).
_FIRMA = re.compile(r"inbox\.py\s+send\b[^\n;&|]*?--from[=\s]+[\"']?([\w.-]+)")


def _addressee(db: sqlite3.Connection, sid: str) -> str | None:
    fila = db.execute("select data from session_message where session_id = ? and type = 'user'"
                      " order by time_created limit 1", (sid,)).fetchone()
    texto = message_text(fila)
    token = r"[\w-]+(?:\.[\w-]+)*"
    m = (re.match(r"[\s\"'`]*TO:\s*(" + token + r")", texto)
         or re.match(r"[\s\"'`]*[Ee]res\s+(?:(?:el|la)\s+)?((?:PM|Director)-" + token + r"|PO)(?![\w-]|\.[\w-])", texto))
    return plain(m.group(1)) if m else None


def _signers(db: sqlite3.Connection, sid: str) -> set[str]:
    filas = db.execute("select data from session_message where session_id = ? and type = 'assistant'"
                       " and data like '%--from%'", (sid,))
    return {plain(n) for (datos,) in filas for cmd in commands(datos)
            for n in _FIRMA.findall(cmd)}

def _read_rows(db: sqlite3.Connection):
    """Todas las lecturas de buzón de sesiones top-level no archivadas, de nueva a vieja.

    Un solo barrido: un LIKE por buzón recorre la tabla entera (~2 s con la base real y
    25 buzones superan el presupuesto del reap). Quien lo usa filtra por buzón en Python.
    """
    return db.execute(
        "select m.session_id, s.directory, m.data from session_message m"
        " join session_v2 s on s.id = m.session_id"
        " where m.type = 'assistant' and s.parent_id is null and s.time_archived is null"
        " and (m.data like '%inbox.py read %' or m.data like '%relay.py inbox read %'"
        " or m.data like '%relay.pyz inbox read %'"
        " or m.data like '%relay inbox read %') order by m.time_created desc").fetchall()

def _identidad(db: sqlite3.Connection, sid: str, cache: dict | None) -> tuple:
    """(addressee, signers) de la sesión, memoizados dentro de un mismo barrido."""
    if cache is not None and sid in cache:
        return cache[sid]
    ident = (_addressee(db, sid), _signers(db, sid))
    if cache is not None:
        cache[sid] = ident
    return ident

def find_all_sessions(db: sqlite3.Connection, root: str, pm: str, _rows=None,
                      _ident: dict | None = None) -> list[str]:
    """Todas las sesiones que cumplen la regla de find_session, de nueva a vieja.

    La primera es la vigente (lo que find_session retorna); el resto son reemplazadas.
    """
    read = re.compile(r"(?:inbox\.py|relay(?:\.py|\.pyz)?\s+inbox)\s+read\s+(\S+)\s+" + re.escape(pm) + r"(?![\w.-])")
    real = os.path.realpath(root)
    out: list[str] = []
    candidatas = barrido.CANDIDATAS_REAP.get(root) if _rows is None else None
    if candidatas is not None:
        # REAP-COSTO: dentro del reap solo se leen mensajes de las sesiones que
        # el cursor marcó como nuevas (o dentro de su ventana de inactividad).
        # Con el conjunto vacío no se toca session_message: ni una consulta.
        if not candidatas:
            return []
        marcas = ",".join("?" for _ in candidatas)
        rows = db.execute(
            "select m.session_id, s.directory, m.data from session_message m"
            " join session_v2 s on s.id = m.session_id"
            " where m.type = 'assistant' and s.parent_id is null and s.time_archived is null"
            " and m.session_id in (" + marcas + ")"
            " and (m.data like ? or m.data like ? or m.data like ? or m.data like ?) order by m.time_created desc limit 500",
            (*candidatas, f"%inbox.py read %{pm}%", f"%relay.py inbox read %{pm}%",
             f"%relay.pyz inbox read %{pm}%", f"%relay inbox read %{pm}%")).fetchall()
    elif _rows is None:
        rows = db.execute(
            "select m.session_id, s.directory, m.data from session_message m"
            " join session_v2 s on s.id = m.session_id"
            " where m.type = 'assistant' and s.parent_id is null and s.time_archived is null"
            " and (m.data like ? or m.data like ? or m.data like ? or m.data like ?) order by m.time_created desc limit 500",
            (f"%inbox.py read %{pm}%", f"%relay.py inbox read %{pm}%", f"%relay.pyz inbox read %{pm}%", f"%relay inbox read %{pm}%",)).fetchall()
    else:  # mismo conjunto que el LIKE por buzón con límite 500, filtrado en Python
        rows = [r for r in _rows if pm in r[2]][:500]
    for sid, cwd, data in rows:
        if sid in out:
            continue  # una sesión con varias lecturas cuenta una vez
        to, firmas = _identidad(db, sid, _ident)
        if to not in (None, plain(pm)) or (to is None and firmas - {plain(pm)}):
            continue  # another PM read this mailbox to check on it; it is not pm's session
        for cmd in commands(data):
            for path in read.findall(cmd):
                path = os.path.join(cwd, os.path.expanduser(path.strip("'\"")))
                # the mailbox itself, its repo, or a path from before the mailbox moved: on
                # 2026-11-05 PMs that had read portafolio/gestion/inbox never woke after the move
                named = inbox.named_mailbox(path)
                if real == os.path.realpath(path) or (named and real == os.path.realpath(named)):
                    out.append(sid)
                    break
    return out

def find_session(db: sqlite3.Connection, root: str, pm: str) -> str | None:
    if pm_sessions.managed(pm):
        return pm_sessions.current(db, root, plain(pm))
    sids = find_all_sessions(db, root, pm)
    return sids[0] if sids else None

def idle_since(db: sqlite3.Connection, sid: str) -> int:
    return db.execute("select time_idle from session_v2 where id = ?", (sid,)).fetchone()[0] or 0

def busy(db: sqlite3.Connection, sid: str) -> bool:
    b, i = db.execute("select time_busy, time_idle from session_v2 where id = ?", (sid,)).fetchone()
    return (b or 0) > (i or 0)

def failed_turn(db: sqlite3.Connection, sid: str) -> tuple[float, str] | None:
    """(when, error) if the session's last turn ended in a failure, else None."""
    row = db.execute("select time_created, data from session_message where session_id = ?"
                     " and type = 'idle' order by time_created desc limit 1", (sid,)).fetchone()
    try:
        data = json.loads(row[1]) if row else {}
    except ValueError:
        return None
    if not isinstance(data, dict) or data.get("outcome") != "failed":
        return None
    err = data.get("error") or {}
    return row[0], (err.get("message") if isinstance(err, dict) else str(err)) or "unknown error"

def alert_failed(db: sqlite3.Connection, root: str, pm: str, sid: str) -> str | None:
    """Tell PO, once per failed turn, that pm's session fails when woken: waking it again would fail
    the same way, and nobody reads its mailbox until someone relaunches it."""
    failed = failed_turn(db, sid)
    if not failed:
        return None
    mark = f"failed {sid} {failed[0]:.0f}"
    try:
        with open(wake_nucleo.log_path(root), encoding="utf-8") as f:
            if any(mark in line for line in f):
                return mark
    except FileNotFoundError:
        pass
    wake_nucleo.log(root, pm, f"{mark}: {failed[1]}")
    if pm == roles.po(root):
        # 2026-11-13..16: el PO caído se avisaba a sí mismo; cada aviso lo despertaba, el turno
        # volvía a fallar y dejó 673 «PO no responde» en su buzón. Queda en el log, nada más.
        return mark
    unread = [m.id for m in inbox.messages(root, pm) if m.unread]
    inbox.send(root, roles.po(root), "barrido",
               f"[bloqueo] {pm} no responde: su sesión {sid} terminó su último turno con error ({failed[1]}). "
               f"Tiene {len(unread)} sin leer. Despertarla de nuevo falla igual: relánzalo en una "
               f"sesión registrada con wake.py --pm y --reemplazar {sid}.")
    return mark

def opencode() -> str:
    return shutil.which("opencode") or os.path.expanduser("~/.opencode/bin/opencode")

def last_prompt(db: sqlite3.Connection, sid: str) -> str:
    return wake_nucleo.prompt_text(db.execute("select data from session_message where session_id = ?"
                                  " and type = 'user' order by time_created desc limit 1",
                                  (sid,)).fetchone())

def _ticket_from_prompt(db: sqlite3.Connection, sid: str) -> str | None:
    row = db.execute("select data from session_message where session_id = ? and type = 'user'"
                     " order by time_created limit 1", (sid,)).fetchone()
    txt = message_text(row) if row else ""
    m = re.search(r"TO:\s*dev\s+([\w-]+)", txt, re.IGNORECASE)
    if m:
        return m.group(1)
    # fallback on raw prompt_text (json dumped)
    raw = wake_nucleo.prompt_text(row) if row else ""
    m2 = re.search(r"TO:\s*dev\s+([\w-]+)", raw, re.IGNORECASE)
    return m2.group(1) if m2 else None

def _shell_calls(db: sqlite3.Connection, sid: str):
    """Yield (command, output) for every shell call the session ran."""
    for (data,) in db.execute("select data from session_message where session_id = ?"
                              " and type = 'assistant'", (sid,)):
        try:
            parts = json.loads(data).get("content") or []
        except (ValueError, AttributeError):
            continue
        for part in parts:
            if not isinstance(part, dict) or part.get("type") != "tool":
                continue
            state = part.get("state") or {}
            cmd = (state.get("input") or {}).get("command") if isinstance(state.get("input"), dict) else None
            if not cmd:
                continue
            out = state.get("content")
            if isinstance(out, list):
                out = "".join(c.get("text", "") for c in out if isinstance(c, dict))
            yield cmd, out if isinstance(out, str) else ""

# What `git commit` prints on success: "[main 4c60886a] subject". Only that line names a commit
# the session made; any other hex in the session (git log, a pasted diff, a timestamp) does not.
COMMIT_LINE = re.compile(r"^\s*\[[^\]\s]+ ([0-9a-f]{7,40})\]", re.MULTILINE)
GIT_COMMIT = re.compile(r"\bgit\b[^|;&\n]*\bcommit\b")  # also `git -C <repo> commit`

def _commits_of(db: sqlite3.Connection, sid: str) -> list[str]:
    shas: list[str] = []
    for cmd, out in _shell_calls(db, sid):
        if GIT_COMMIT.search(cmd):
            shas += [s for s in COMMIT_LINE.findall(out) if s not in shas]
    return shas

def _has_inbox_send(db: sqlite3.Connection, sid: str, to: str | None = None) -> bool:
    """The session itself ran `inbox.py send` (to `to`, when given), not just read a file that
    mentions it."""
    want = re.compile(rf"--to[ =]['\"]?{re.escape(to)}\b") if to else None
    return any(("inbox.py send" in cmd or "inbox send" in cmd) and (want is None or want.search(cmd))
               for cmd, _ in _shell_calls(db, sid))

def _has_delivery_evidence(db: sqlite3.Connection, sid: str, ticket: str | None, repo: str, root: str) -> bool:
    """entrega verificable por script — mensaje en buzón del PM o artefacto comprometido."""
    if not ticket or ticket == "?":
        # ticket desconocido no puede tener reported/file, solo inbox send cuenta
        if _has_inbox_send(db, sid):
            return True
        return False
    # 1) mensaje en buzón del PM con resultado
    if _has_inbox_send(db, sid):
        return True
    # 2) fila STATUS en reported
    if wake_nucleo._is_reported(ticket, repo):
        return True
    # 3) artefacto archivo: expected del log o reporte canónico
    log_expected = wake_nucleo._load_log_expected(root)
    exp = log_expected.get(sid)
    if exp and wake_nucleo._expected_exists(exp, repo):
        return True
    # reporte canónico por ticket
    gr = gestion.raiz_gestion(repo)
    for pat in [os.path.join(gr, "epic-*", "reports", f"{ticket}.md"),
                os.path.join(gr, "epic-*", "reports", f"{ticket}.*")]:
        if glob.glob(pat):
            return True
    return False

def _resolve_pm(db: sqlite3.Connection, root: str, sid: str, title: str | None,
                parent_id) -> str:
    # 1) inbox/.lanzar/log
    lp = os.path.join(root, ".lanzar", "log")
    try:
        with open(lp, encoding="utf-8") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    e = json.loads(line)
                except ValueError:
                    continue
                if e.get("session") == sid and e.get("pm"):
                    return e["pm"]
    except FileNotFoundError:
        pass
    # 2) addressee del dev — solo si es PM/PO, no "dev"
    try:
        pm = _addressee(db, sid)
        if pm and (pm.startswith("PM-") or pm == roles.po(root)):
            return pm
    except Exception:
        pass
    # 3) parent
    if parent_id:
        try:
            pm2 = _addressee(db, parent_id)
            if pm2 and (pm2.startswith("PM-") or pm2 == roles.po(root)):
                return pm2
        except Exception:
            pass
        # fallback: parent may be a dev too, try its parent recursively? busca por title en STATUS
        # si parent no tiene PM, busca el PM del ticket en STATUS

    # 4) signers
    try:
        s = _signers(db, sid)
        for n in s:
            if n.startswith("PM-"):
                return n
        if s:
            return next(iter(s))
    except Exception:
        pass
    # 5) inferir del ticket en STATUS
    ticket = wake_nucleo._ticket_from_title(title) or _ticket_from_prompt(db, sid)
    if ticket:
        gr = os.path.dirname(root)  # root is always <gestion>/inbox
        for pat in [os.path.join(gr, "epic-*", "STATUS.md"),
                    os.path.join(gr, "epic-*", "STATUS-*.md")]:
            for path in glob.glob(pat):
                try:
                    with open(path, encoding="utf-8") as f:
                        for line in f:
                            if ticket in line:
                                m = re.search(r"PM-[\w-]+", line)
                                if m:
                                    return m.group(0)
                except Exception:
                    continue
    return roles.po(root)

# --- REAP-COSTO: destino, cursor incremental y registro de pasadas -----------

def repo_principal(arg: str, root: str | None = None) -> str:
    """El reap corre en el checkout principal del buzón, nunca en la carpeta de
    la instancia líder (que a veces es un worktree de dev).

    Un worktree de dev declara su `project` en scrum-dev.json; si no hay
    metadata, se deduce del gitdir (`<principal>/.git/worktrees/<nombre>`).
    Sin forma de resolverlo, o si el repo resuelto no apunta a este buzón,
    se rechaza con un mensaje visible en vez de barrer el repo equivocado.
    """
    repo = os.path.abspath(arg)
    if not os.path.exists(os.path.join(repo, ".git")):
        raise SystemExit(f"{arg}: no es un repo (sin .git); --reap toma el repo registrado")
    if os.path.isfile(os.path.join(repo, ".git")):
        project = None
        try:
            from dw import nucleo as dw_nucleo
            project = (dw_nucleo.metadata(repo) or {}).get("project")
        except (ImportError, ValueError, OSError):
            pass
        if not project:
            try:
                with open(os.path.join(repo, ".git"), encoding="utf-8") as f:
                    puntero = f.read().strip()
                if puntero.startswith("gitdir: "):
                    gitdir = os.path.abspath(os.path.join(repo, puntero[8:].strip()))
                    if os.path.basename(os.path.dirname(gitdir)) == "worktrees":
                        project = os.path.dirname(os.path.dirname(os.path.dirname(gitdir)))
            except OSError:
                pass
        if not project or not os.path.isdir(os.path.join(project, ".git")):
            raise SystemExit(f"{arg}: worktree sin checkout principal registrado; "
                             "pásale el repo de la app declarado en .scrum.toml")
        repo = os.path.abspath(project)
    if root is not None and gestion.declarada(repo) is not None:
        if os.path.realpath(gestion.inbox_root(repo)) != os.path.realpath(root):
            raise SystemExit(f"{repo}: no es el repo registrado del buzón {root} "
                             "(.scrum.toml apunta a otro inbox)")
    return repo


def _ruta_reap(root: str, nombre: str) -> str:
    """<gestion>/.sesiones/<nombre>: root siempre es <gestion>/inbox."""
    return os.path.join(os.path.dirname(os.path.abspath(root)), REAP_DIR, nombre)


def _cursor_leer(root: str) -> dict:
    try:
        with open(_ruta_reap(root, REAP_CURSOR), encoding="utf-8") as f:
            datos = json.load(f)
        if isinstance(datos, dict):
            return {str(k): float(v) for k, v in datos.items()}
    except (OSError, ValueError, TypeError):
        pass
    return {}


def _cursor_guardar(root: str, cursor: dict) -> None:
    destino = _ruta_reap(root, REAP_CURSOR)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    tmp = destino + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(cursor, f, ensure_ascii=False, sort_keys=True)
    os.replace(tmp, destino)


def _reap_ultima(root: str, buzon: str) -> dict | None:
    """Ultima fila real de reap.jsonl de este buzón, o None."""
    try:
        with open(_ruta_reap(root, REAP_JSONL), encoding="utf-8") as f:
            filas = [json.loads(linea) for linea in f if linea.strip()]
    except (OSError, ValueError):
        return None
    for fila in reversed(filas):
        if isinstance(fila, dict) and fila.get("buzon") == buzon:
            return fila
    return None


def _reap_debe_correr(root: str, ahora: float | None = None,
                      intervalo: float | None = None) -> bool:
    """Mientras no haya evidencia de pasadas < 5 s, una pasada cada 10 min."""
    ahora = time.time() if ahora is None else ahora
    intervalo = umbrales.reap_intervalo_s if intervalo is None else intervalo
    ultima = _reap_ultima(root, os.path.abspath(root))
    return ultima is None or (ahora - float(ultima.get("ts", 0))) >= intervalo


def _reap_registrar(root: str, repo: str, duracion_s: float, sesiones: int,
                    ahora: float | None = None, ruta: str | None = None) -> dict:
    """Una fila por pasada real: duración, sesiones leídas y buzón."""
    ahora = time.time() if ahora is None else ahora
    fila = {"ts": ahora, "buzon": os.path.abspath(root), "repo": os.path.abspath(repo),
            "duracion_s": round(duracion_s, 3), "sesiones": sesiones}
    destino = ruta or _ruta_reap(root, REAP_JSONL)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    with open(destino, "a", encoding="utf-8") as f:
        f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")
    return fila


def _ex_pms_pendientes(root: str | None) -> set:
    """Ids de PMs reemplazados que el reap todavía puede borrar.

    El registro `.pm-sessions.json` solo guarda el id vigente de cada buzón: el
    ex-PM sale del campo `replaces` de un alta en curso o de la línea
    `relevo <vieja> -> <nueva>` que `pm_sessions._anotar_relevo` deja en
    `.wakes.log` (el archivo del registro). Sin esa huella una raíz ajena es un
    dev, no un PM pendiente: no se leen sus mensajes.
    """
    if not root:
        return set()
    ids: set = set()
    for entry in pm_sessions.registry(root).values():
        if isinstance(entry, dict) and entry.get("replaces"):
            ids.add(entry["replaces"])
    try:
        with open(nucleo.ruta_log(root), encoding="utf-8") as f:
            for line in f:
                match = re.search(r"\brelevo\s+(\S+)\s*->\s*(\S+)", line)
                if match:
                    ids.add(match.group(1))
    except OSError:
        pass
    return ids


def sesiones_para_reap(db, cursor_ms: float, ahora_ms: float,
                       inactividad_ms: float, root: str | None = None) -> tuple[set, float]:
    """Sesiones cuyos mensajes hay que leer en esta pasada.

    Las que avanzaron desde el cursor, las que siguen dentro de su ventana de
    inactividad (time_busy/time_idle viven en session_v2, no en mensajes) y los
    PM reemplazados con huella en el registro o su archivo que el reap
    todavía tiene que borrar. Solo consulta metadata: con N sesiones viejas sin
    cambios no lee ningún mensaje. `time_updated` no existe en fixtures viejas:
    cae a time_created.
    """
    vigentes: set = set()
    ex_pms: set = set()
    if root:
        try:
            vigentes = {e.get("id") for e in pm_sessions.registry(root).values()
                        if isinstance(e, dict) and e.get("id")}
        except Exception:
            pass
        ex_pms = _ex_pms_pendientes(root)
    base = ("select id, parent_id, {reloj}, time_busy, time_idle from session_v2"
            " where time_archived is null")
    try:
        filas = db.execute(base.format(reloj="time_updated")).fetchall()
    except sqlite3.OperationalError:
        filas = db.execute(base.format(reloj="time_created")).fetchall()
    candidatas: set = set()
    max_upd = cursor_ms
    for sid, padre, upd, busy, idle in filas:
        upd = upd or 0
        if upd > max_upd:
            max_upd = upd
        if upd > cursor_ms:
            candidatas.add(sid)
            continue
        if root and padre is None and sid in ex_pms and sid not in vigentes:
            candidatas.add(sid)  # PM reemplazado pendiente en el registro/archivo
            continue
        marca = max(busy or 0, idle or 0)
        if marca and ahora_ms - marca <= inactividad_ms:
            candidatas.add(sid)
    return candidatas, max_upd


def ciclo_incremental(repo: str, root: str, correr, db_path: str = DB,
                      en_seco: bool = False, ahora: float | None = None,
                      registrar=None, avisar=None) -> dict:
    """Una pasada del reap: cursor por buzón, lectura incremental, registro y aviso.

    `correr` inyecta el trabajo (en producción, `vigilar.ciclo` desde `main`)
    para los candados; `registrar`/`avisar` son dobles de `_reap_registrar` y
    `barrido.avisar_reap_lento`.
    """
    t0 = time.monotonic()
    ahora_s = time.time() if ahora is None else ahora
    u = umbrales.leer(root)
    buzon = os.path.abspath(root)
    cursor = _cursor_leer(root).get(buzon, 0)
    try:
        db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    except sqlite3.Error:
        db = None
    if db is None:
        candidatas, max_upd = set(), cursor
    else:
        try:
            candidatas, max_upd = sesiones_para_reap(
                db, cursor, ahora_s * umbrales.MS_POR_SEG,
                u["inactividad_min"] * umbrales.SEG_POR_MIN * umbrales.MS_POR_SEG,
                root=root)
        finally:
            db.close()
    barrido.CANDIDATAS_REAP[root] = candidatas
    aviso = None
    try:
        correr()
    finally:
        barrido.CANDIDATAS_REAP.pop(root, None)
    duracion = time.monotonic() - t0
    if not en_seco:
        todos = _cursor_leer(root)
        todos[buzon] = max_upd
        _cursor_guardar(root, todos)
        (registrar or _reap_registrar)(root, repo, duracion, len(candidatas), ahora_s)
        aviso = (avisar or barrido.avisar_reap_lento)(
            root, duracion, umbrales.reap_alarma_s, buzon=os.path.basename(root))
        if aviso:
            wake_nucleo.log(root, "reap", aviso)
    return {"duracion_s": duracion, "sesiones": len(candidatas), "aviso": aviso}


def detectar_terminados(repo: str, db_path: str = DB, en_seco: bool = False) -> list[str]:
    """El sweep como respaldo del paso comun de deteccion de devs terminados.

    Comparte cursor (`reap-cursor.json` por buzon), candado (`_reap_try_lock`:
    si el reap esta en curso vuelve [] sin repetir la lectura de historial) y
    deduplicacion por buzon (`.aviso-dev`) con el `--reap`. Solo corre el paso
    del nucleo contra el puerto; conserva sus tareas de mantenimiento el sweep.
    Sin telemetria del reap (no escribe `reap.jsonl` ni avisa reap lento).

    Filtros del adapter, todos sobre metadata y registro, antes de que el
    nucleo lea historial: solo sesiones de lanzar/log de este buzon, dentro de
    la ventana (`recent_ms`) y sin job en segundo plano fresco (el puerto trae
    la tabla; fresco = espera su suite sin marcar, colgado = el nucleo avisa).
    El nucleo decide cuando y a quien avisar, con su evidencia (commits de la
    sesion, ultimo mensaje del turno, fila en reported o artefacto, candados
    tocados y motivo colgado con el id del job); un envio fallido queda
    pendiente y la proxima pasada lo reintenta.
    """
    root = gestion.inbox_root(repo)  # the app repo: its commits are where the candados live
    if not os.path.exists(db_path) or not os.path.isdir(root):  # a stale root: never recreate it
        return []
    candado = wake_nucleo._reap_try_lock(repo)
    if candado is None:
        return []  # el reap esta en curso: no se repite la lectura de historial
    try:
        ahora_s = time.time()
        ahora_ms = ahora_s * umbrales.MS_POR_SEG
        u = umbrales.leer(root)
        buzon = os.path.abspath(root)
        cursor = _cursor_leer(root).get(buzon, 0)
        try:
            db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        except sqlite3.Error:
            return []
        try:
            candidatas, max_upd = sesiones_para_reap(
                db, cursor, ahora_ms,
                u["inactividad_min"] * umbrales.SEG_POR_MIN * umbrales.MS_POR_SEG,
                root=root)
        finally:
            db.close()
        # Solo lanzar/log de este buzon (sin registro no se consulta historial:
        # un buzon nuevo nunca reclama devs de otro, como el reap incremental).
        log_sids = wake_nucleo._load_log_sids(root)
        candidatas &= log_sids
        # Ya avisados: la dedup compartida evita repetir su historial.
        candidatas -= inbox.devs_procesados(root)
        if candidatas:
            try:
                db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
            except sqlite3.Error:
                return []
            try:
                marcas = {sid: (busy or 0, idle or 0) for sid, busy, idle in
                          db.execute("select id, time_busy, time_idle from session_v2"
                                     ).fetchall() if sid in candidatas}
            finally:
                db.close()
            # Noticia vieja no avisa: fuera de la ventana no es novedad.
            candidatas = {sid for sid in candidatas
                          if (marcas.get(sid, (0, 0))[0] or marcas.get(sid, (0, 0))[1])
                          and ahora_ms - max(marcas[sid]) <= u["recent_ms"]}
        h = _puerto(root, db_path)
        if candidatas:
            # Job en segundo plano fresco: espera su suite sin avisar ni marcar;
            # colgado mas alla del tope lo ve el nucleo.
            frescos = set()
            for sid in sorted(candidatas):
                try:
                    pend = h.trabajo_pendiente(sid)
                except Exception:
                    pend = None
                if pend is not None and ahora_ms - (pend[1] or 0) <= u["job_tope_ms"]:
                    frescos.add(sid)
            candidatas -= frescos
        lineas = wake_nucleo.detectar_terminados(h, root, candidatas=candidatas, en_seco=en_seco)
        if not en_seco:
            todos = _cursor_leer(root)
            todos[buzon] = max_upd
            _cursor_guardar(root, todos)
        return lineas
    finally:
        candado.close()


def interrumpir_turno(sid: str):
    """Corta el turno en curso de la sesión (verificado en runtime)."""
    return pm_sessions.api(opencode(), "session.interrupt", sid)


def _puerto_local(root: str, db_path: str | None = None):
    """El puerto de este harness (harness.py hermano), cargado por ruta."""
    import importlib.util
    ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "harness.py")
    spec = importlib.util.spec_from_file_location("puerto_opencode_local", ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["puerto_opencode_local"] = mod
    spec.loader.exec_module(mod)
    return mod.crear(root, db_path=db_path)


def _borrar_sesion(sid: str, runner=None, archivo=None,
                   db_path: str | None = None, root: str | None = None) -> None:
    """Borra la sesión después de archivarla por el puerto (nunca se pierde una sesión sin archivo).

    `archivo(sid, destino, h)` es el punto de archivo; por defecto usa el puerto.
    Si archivar lanza, el `delete` real no se corre y el reap sigue.
    """
    if root is None:
        raise RuntimeError(f"sin buzón no se archiva ni se borra {sid}")
    h = _puerto_local(root, db_path=db_path)
    if archivo is None:
        archivo = lambda sid_, destino, h_: h_.archivar(sid_, destino)
    destino = os.path.join(os.path.dirname(os.path.abspath(root)), ".sesiones")
    archivo(sid, destino, h)
    if runner is not None:
        runner(sid)
        return
    r = subprocess.run([opencode(), "session", "delete", sid],
                       capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(((r.stderr or r.stdout) or f"exit {r.returncode}").strip())


def sweep(repo: str, now: float | None = None, idle: float | None = None,
          stale: float | None = None, send=None) -> list[str]:
    """Nudge every idle PM once per idle stretch, then wake every registered
    PM mailbox with unread mail and a free session (M-117, like barrer).

    Returns one decision per PM with a session."""
    root = gestion.inbox_root(repo)
    u = umbrales.leer(root)
    if idle is None:
        idle = u["idle_s"]
    if stale is None:
        stale = u["stale_s"]
    pausa_idle = u["pausa_idle_s"]
    pausa_alerta = u["pausa_alerta_s"]
    if send is None:
        send = send_prompt
    now = time.time() if now is None else now
    done: list[str] = []
    # aviso de dev terminado: el paso comun como respaldo (mismo cursor,
    # candado y dedup que el --reap; el sweep conserva sus tareas).
    try:
        done.extend(detectar_terminados(repo, DB))
    except Exception:
        pass
    # cierre automático de reported con commit ya en origin/main (dueño 2026-11-11).
    try:
        done.extend(cierre_auto.barrido(repo))
    except Exception:
        pass
    paused = inbox.pause(root)
    if paused and not paused["owner"] and wake_nucleo._once(root, f"pausa-sin-dueno {wake_nucleo._mtime(root, '.pausa')}"):
        inbox.send(root, roles.po(root), "barrido", "[bloqueo] inbox/.pausa no dice quién la tiene: nadie "
                   "vigila que avance. Escribe en su primera línea `<PM> <ticket>` o quítala.")
        done.append("pause without owner, the PO was told")
    db = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
    try:
        for pm in inbox.mailboxes(root):
            sid = pm.startswith("PM-") and find_session(db, root, pm)
            if not sid:
                continue
            # Sin time_idle (nunca tuvo turno) el idle cuenta desde time_created:
            # desde la época 0 daría ~56 años y la saltaría como stale (RELEVO-SIN-WAKE).
            base = db.execute("select time_idle, time_created from session_v2 where id = ?",
                              (sid,)).fetchone()
            base_ms = (base[0] or base[1]) if base else None
            if not base_ms:
                continue
            idle_for = now - base_ms / umbrales.MS_POR_SEG
            owner = paused and pm == paused["owner"]
            if busy(db, sid) or not (pausa_idle if owner else idle) <= idle_for <= (
                    float("inf") if owner else stale):
                continue
            if alert_failed(db, root, pm, sid):  # paused or not: a PM that cannot wake needs a new one
                done.append(f"{pm} {sid}: its last turn failed, the PO was told")
                continue
            if paused and not owner:
                done.append(f"{pm} {sid}: paused ({paused['owner'] or 'no owner'})")
                continue
            if NUDGE_MARK in last_prompt(db, sid):
                if owner and idle_for >= pausa_alerta and wake_nucleo._once(root, f"pausa-idle {sid} {idle_since(db, sid)}"):
                    inbox.send(root, roles.po(root), "barrido",
                               f"[bloqueo] Pausa activa ({paused['ticket']}) y su dueño {pm} lleva "
                               f"{idle_for / umbrales.SEG_POR_MIN:.0f} min idle tras el empujón: nadie más puede "
                               f"trabajar. Revisa su sesión registrada {sid}.")
                    wake_nucleo.log(root, pm, f"pause owner idle {idle_for / umbrales.SEG_POR_MIN:.0f} min, PO told")
                    done.append(f"{pm} {sid}: pause owner idle, the PO was told")
                    continue
                done.append(f"{pm} {sid}: already nudged, waiting for news")
                continue
            text = PAUSE_NUDGE if owner else NUDGE
            if not dispatch(db, root, pm, sid,
                            text.format(pm=pm, minutes=round(idle_for / umbrales.SEG_POR_MIN), ticket=(paused or {}).get("ticket")),
                            send):
                continue
            wake_nucleo.log(root, pm, f"nudged {sid} after {idle_for / umbrales.SEG_POR_MIN:.0f} min idle")
            done.append(f"{pm} {sid}: nudged after {idle_for / umbrales.SEG_POR_MIN:.0f} min idle")
        # DESPERTAR-SIN-ESPERA (M-117): tras el empuje de idles, despierta
        # los buzones registrados con no-leidos y sesion libre, como hace
        # barrer. run() reusa el bucle: busy deja linea y queda para el
        # siguiente ciclo; la sesion que no despierta hoy no se insiste en
        # esta pasada (sin registro o sin sesion: se salta en silencio).
        for pm, entry in sorted(pm_sessions.registry(root).items()):
            if not pm.startswith("PM-"):
                continue
            if (not isinstance(entry, dict) or entry.get("creating")
                    or not entry.get("id")):
                continue
            if entry.get("harness", "opencode") != "opencode":
                continue
            if paused and pm != paused["owner"]:
                continue
            if not any(m.unread for m in inbox.messages(root, pm)):
                continue
            sid = find_session(db, root, pm)
            if not sid:
                continue
            if alert_failed(db, root, pm, sid):
                done.append(f"{pm} {sid}: its last turn failed, the PO was told")
                continue
            done.append(f"{pm} " + run(root, pm, send=send))
    finally:
        db.close()
    # GitHub no escribe al buzón por sí solo. El barrido de 5 min recupera el aviso
    # aunque el PM haya abierto el PR y olvidado enviarlo al PO.
    for notice in pr_watch.scan(repo):
        wake_nucleo.log(root, "prs", notice)
        done.append(notice)
    if any(m.unread for m in inbox.messages(root, roles.po(root))):
        with closing(sqlite3.connect(f"file:{DB}?mode=ro", uri=True)) as check:
            po = find_session(check, root, roles.po(root))
            ready = po and not busy(check, po)
        if ready:
            # No retener el barrido esperando un turno. run conserva candado y dedup
            # normales; el watcher y el siguiente barrido atienden lo que llegue busy.
            done.append(roles.po(root) + " " + run(root, roles.po(root), send=send))
    return done

def reap(repo: str, older: float = 24.0) -> list[str]:
    """Reap the stale worktrees and idle postgres of the app repo; log what it did in its mailbox."""
    root = gestion.inbox_root(repo)
    lines = stale_worktrees.reap(repo, "main", stale_worktrees.in_use(), older)
    lines += stale_worktrees.stop_postgres(stale_worktrees.PG_ROOT, older)
    for line in lines:
        if not line.startswith("kept"):
            wake_nucleo.log(root, "reap", line)
    return lines or ["nothing to reap"]

def send_prompt(sid: str, text: str):
    # El endpoint exige un ID existente. La CLI run --session puede crearlo si desapareció.
    return pm_sessions.api(opencode(), "session.prompt", sid, {"text": text, "delivery": "queue"})

FOCO_MARK = "Ancla de foco"

def _foco_pendiente(db, sid: str) -> bool:
    """Sesión nueva, o compactada después de la última ancla entregada: la regla 10 pedía
    releerla y en 3 días se hizo en 7 de 22 tramos (2026-11-17); ahora la trae el despertar."""
    if not last_prompt(db, sid):
        return True
    comp = db.execute("select max(time_created) from session_message where session_id = ?"
                      " and type = 'compaction'", (sid,)).fetchone()[0]
    if comp is None:
        return False
    dada = db.execute("select max(time_created) from session_message where session_id = ?"
                      " and type = 'user' and data like ?", (sid, f"%{FOCO_MARK}%")).fetchone()[0]
    return dada is None or dada < comp

def _con_foco(db, root: str, pm: str, sid: str, text: str) -> str:
    try:
        carpeta = os.path.join(os.path.dirname(os.path.abspath(root)), "focus")
        if not os.path.isdir(carpeta) or not _foco_pendiente(db, sid):
            return text
        ancla = focus.anchor_pm(carpeta, pm)
    except Exception:
        return text  # el foco nunca impide despertar
    return (f"{FOCO_MARK} de {pm} (sesión nueva o recién compactada): léela entera antes de "
            f"actuar; manda sobre tu resumen de la conversación.\n\n{ancla}\n\n---\n\n{text}")

def dispatch(db, root, pm, sid, text, send) -> bool:
    try:
        with pm_sessions.locked(root):
            if find_session(db, root, pm) != sid or busy(db, sid):
                return False
            text = _con_foco(db, root, pm, sid, text)
            if not last_prompt(db, sid):
                text = (f"TO: {pm}\nEres la sesión principal registrada de Agent Relay para {pm}. "
                        f"Lee la skill scrum-kanban-agents y usa tu buzón en {root}.\n\n" + text)
            send(sid, text)
            return True
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        wake_nucleo.log(root, pm, f"wake failed for {sid}: {exc}")
        return False

# Driver opencode: las 3 operaciones del harness (spec despertar-multi-harness).
# Todo lo que lee la base de opencode o la invoca vive aqui; el bucle vive en
# scripts/despertar_nucleo.py y este driver solo le inyecta estas operaciones.
def encontrar_sesion(db, root, pm) -> str | None:
    """Del buzon a la sesion del harness."""
    return find_session(db, root, pm)

def sesion_ocupada(db, sid: str) -> bool:
    """Si la sesion tiene un turno activo."""
    return busy(db, sid)

def entregar_aviso(db, root, pm, sid: str, texto: str, send) -> bool:
    """Lleva el aviso sin abrir un turno interactivo."""
    return dispatch(db, root, pm, sid, texto, send)

def run(root: str, pm: str, send=None) -> str:
    """Wake pm's session while new unread ids arrive. Returns the last decision logged."""
    # DESPERTAR-SIN-ESPERA (dueno 2026-11-24): con la sesion ocupada el
    # bucle registra `busy: <sid>` y termina sin dormir; el reintento lo
    # hace la siguiente pasada, que lleva todo lo no leido junto.
    if send is None:
        send = send_prompt
    with nucleo.candado_buzon(root, pm) as libre:
        if not libre:
            return "another waker is on it"
        # COSTO-FONDO: sin nada que entregar no se abre la base: el bucle
        # diría lo mismo ("nothing new unread") tras el scan de sesiones.
        if not any(m.unread for m in inbox.messages(root, pm)):
            return "nothing new unread"
        db = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
        try:
            return _loop(db, root, pm, send)
        finally:
            db.close()

def _loop(db, root, pm, send) -> str:
    script = os.path.abspath(inbox.__file__)

    def tras(sid: str) -> str | None:
        if alert_failed(db, root, pm, sid):
            return "the turn failed, the PO was told"
        return None

    return nucleo.bucle_despertar(
        root, pm,
        no_leidos=lambda: [m for m in inbox.messages(root, pm) if m.unread],
        anunciados=lambda sid: wake_nucleo.woken_ids(root, pm, sid),
        encontrar_sesion=lambda: encontrar_sesion(db, root, pm),
        ocupada=lambda sid: sesion_ocupada(db, sid),
        # M-629 (R4, fix 3): pasado el tope de reenvios sin ack el aviso es
        # el resumen, no el cuerpo (resumen_wake; None = entrega normal).
        construir_aviso=lambda ids: inbox.resumen_wake(root, pm) or TEXT.format(
            pm=pm, ids=", ".join(ids), script=script, root=root),
        entregar=lambda sid, texto: entregar_aviso(db, root, pm, sid, texto, send),
        registrar_decision=lambda what: wake_nucleo.log(root, pm, what),
        mensaje_sin_sesion=lambda: ("skipped: no opencode session registered for this mailbox"
                                    if pm_sessions.managed(pm) else
                                    "skipped: no opencode session has run `relay inbox read`"
                                    " on this mailbox"),
        observar_ronda=lambda msgs: wake_nucleo._stale_bloqueos(root, pm, msgs),
        avisar_sin_sesion=lambda msgs: wake_nucleo._notify_po_bloqueo(root, pm, msgs, "skipped sin sesión"),
        tras_entregar=tras)

def activos(repo: str, minutes: float | None = None, db_path: str = DB, at: float | None = None) -> list[str]:
    """One line per session of repo with activity in the last minutes, newest first.

    The evidence that someone is working is the session's own last activity, not a claim, a
    mailbox or a PID. Why (2026-11-05): the PO told the owner a dev was working, citing a claim in
    `pending` and a PID that did not exist, while the dev had finished an hour before.
    """
    if minutes is None:
        minutes = umbrales.leer(repo)["activos_min"]
    at = time.time() if at is None else at
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        places = [os.path.realpath(repo)] + wake_nucleo.worktrees(repo)
        ever = [d for (d,) in db.execute("select distinct directory from session_v2")]
        if not any(wake_nucleo._inside(d or "", p) for d in ever for p in places):
            # «nadie» must mean nobody now, never a wrong path: on 2026-11-05 13:06 the PO passed the
            # gestion repo, got «nadie» and told the owner the dev was idle while it was working.
            raise SystemExit(f"ninguna sesión de opencode corrió nunca en {repo}: pásale el repo de "
                             "la app, donde corren los agentes")
        rows = db.execute("select id, title, time_updated, directory from session_v2"
                          " where time_updated >= ? order by time_updated desc",
                          ((at - minutes * umbrales.SEG_POR_MIN) * umbrales.MS_POR_SEG,)).fetchall()
        return [f"{datetime.datetime.fromtimestamp(t / umbrales.MS_POR_SEG).strftime('%H:%M:%S')}"
                f"  hace {(at - t / umbrales.MS_POR_SEG) / umbrales.SEG_POR_MIN:4.1f} min  {'busy' if busy(db, sid) else 'idle'}"
                f"  {title}  {sid}" for sid, title, t, d in rows
                if any(wake_nucleo._inside(d or "", p) for p in places)]
    finally:
        db.close()

def _puerto_mod():
    """El modulo puerto opencode (harness.py hermano): pty y plist viven ahi."""
    global _MOD_PUERTO
    try:
        return _MOD_PUERTO
    except NameError:
        pass
    import importlib.util
    ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "harness.py")
    spec = importlib.util.spec_from_file_location("puerto_opencode_mod", ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["puerto_opencode_mod"] = mod
    spec.loader.exec_module(mod)
    _MOD_PUERTO = mod
    return mod


def _puerto(root: str, db_path: str | None = None):
    """El puerto opencode (harness.py hermano) por ruta, con la base dada.

    La vigilancia de `--reap` corre contra el puerto (`scripts/vigilar.py`);
    las funciones de abajo quedan como implementacion local de referencia.
    """
    return _puerto_mod().crear(root, db_path=db_path or DB)


def manage_pm(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="wake.py --pm")
    parser.add_argument("inbox")
    parser.add_argument("buzon", nargs="?")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--adoptar", metavar="ID")
    mode.add_argument("--repo", help="checkout principal para crear una sesión")
    parser.add_argument("--reemplazar", metavar="ID_ACTUAL")
    args = parser.parse_args(argv)
    root = wake_nucleo.mailbox_root(args.inbox)
    with closing(sqlite3.connect(f"file:{DB}?mode=ro", uri=True)) as db:
        if not args.buzon:
            if args.adoptar or args.repo or args.reemplazar:
                parser.error("indica el buzón")
            for pm, entry in sorted(pm_sessions.registry(root).items()):
                print(pm, entry["id"], "vigente" if find_session(db, root, pm) else "bloqueado")
            return 0
        pm = inbox.plain(args.buzon)
        inbox.path_of(root, pm)
        if not args.adoptar and not args.repo:
            if args.reemplazar:
                parser.error("--reemplazar requiere --adoptar o --repo")
            entry = pm_sessions.registry(root).get(pm, {})
            print(pm, entry.get("id", "sin registro"),
                  "vigente" if find_session(db, root, pm) else "bloqueado")
            for sid in find_all_sessions(db, root, pm):
                print("candidata", sid)
            return 0

        def create(sid, title):
            session = pm_sessions.api(opencode(), "session.create", data={
                "id": sid, "title": title, "location": {"directory": repo},
            })
            if session["id"] != sid:
                raise RuntimeError(f"OpenCode devolvió un ID inesperado: {session['id']}")

        if args.repo:
            repo = os.path.realpath(wake_nucleo.repo_arg(args.repo))
            if not pm_sessions.home(repo, root):
                parser.error("--repo debe ser el checkout principal de la app, que declara su "
                             "gestión en .scrum.toml y usa el inbox indicado")
        def active(_db, sid):
            return sid in pm_sessions.api(opencode(), "session.active")

        sid = pm_sessions.configure(db, root, pm, adopt=args.adoptar, replace=args.reemplazar,
                                    create=create, candidates=find_all_sessions, busy=active)
        # El alta o el relevo entregan el correo pendiente en el acto (el mismo run del
        # watcher): el correo que llegó antes no genera ningún cambio después y sin este
        # wake la sesión nueva dormiría hasta el próximo mensaje (RELEVO-SIN-WAKE).
        if any(m.unread for m in inbox.messages(root, pm)):
            run(root, pm)
        print(pm, sid)
        return 0


# EJEC-P3: el barrido lo dispara `inbox.py check`/`lanzar` (sin Programador de
# tareas, igual en macOS y Windows). Este modo lo corre con el líder y la
# cadencia del job que sustituye: si el servicio ya barre, no hay segundo despacho.
BARRIDO_MARCA = ".barrido-check"
KICK_INTERVALO_S = 300


def sweep_completo(repo: str) -> list[str]:
    """La pasada que hacía `--sweep`: check, barrido, reap y archivo.

    Chokepoint de cadencia (EJEC-P3 R2): escriben y respetan la marca tanto
    `--sweep` (servicio) como `--sweep-kick` (check/lanzar), así una pasada
    reciente del servicio no dispara un segundo barrido. El liderazgo sigue en
    `sweep_kick`; aquí solo se decide la cadencia y se hace el trabajo.
    """
    root = wake_nucleo.mailbox_root(repo)
    t0 = costo_fondo.ahora_ms()
    marca = os.path.join(root, BARRIDO_MARCA)
    ahora = time.time()
    try:
        if ahora - os.path.getmtime(marca) < KICK_INTERVALO_S:
            costo_fondo.anotar("sweep", root, t0, "omitido: barrido reciente")
            return ["barrido reciente, se omite este"]
    except OSError:
        pass
    open(marca, "w").close()
    try:
        # El check devuelve 1 cuando informa alertas. El barrido sigue en ambos casos.
        # `--sin-barrido`: este check no vuelve a disparar la pasada en curso.
        inbox.main(["check", root, "--sin-barrido"])
    except Exception as exc:
        print(f"inbox check: {exc}", file=sys.stderr)
    print("\n".join(sweep(repo)) or "nobody idle")
    print("paused: no reap" if inbox.pause(root) else "\n".join(reap(repo)))
    try:
        for line in archivar.archive(repo, tables=False):
            wake_nucleo.log(root, "archivo", line)
            print(line)
    except Exception:
        costo_fondo.anotar("sweep", root, t0, "error")
        raise
    costo_fondo.anotar("sweep", root, t0, "hizo")
    barrido.marcar_barrido(repo)
    return []


def sweep_kick(root: str) -> list[str]:
    """Solo si este proceso es el líder; la cadencia la impone `sweep_completo`."""
    t0 = costo_fondo.ahora_ms()
    if not barrido_lider.soy_lider(root):
        costo_fondo.anotar("sweep", root, t0, "omitido: no-lider")
        return ["no es líder, se omite este barrido"]
    project = next((e.get("project") for e in inbox.launch_records(root)
                    if e.get("project") and os.path.isdir(e["project"])), None)
    if not project:
        return []
    omitido = sweep_completo(project)
    if omitido:
        return omitido
    return [f"barrido disparado: {project}"]


def main(argv: list[str]) -> int:
    if argv[:1] == ["--pm"]:
        try:
            return manage_pm(argv[1:])
        except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as exc:
            print(f"error: {exc}", file=sys.stderr)
            return 2
    if len(argv) in (2, 3) and argv[0] == "--activos":
        repo = os.path.abspath(argv[1])
        mins = float(argv[2]) if len(argv) == 3 else umbrales.leer(repo)["activos_min"]
        print("\n".join(activos(repo, mins)) or f"nadie con actividad en los últimos {mins:g} min")
        return 0
    if len(argv) == 2 and argv[0] == "--cerrar-en-seco":
        repo = wake_nucleo.repo_arg(argv[1])
        print("\n".join(cierre_auto.barrido(repo, en_seco=True)) or "nada que cerrar")
        return 0
    if len(argv) == 2 and argv[0] == "--instala-barrido":
        print(_puerto_mod().instala_barrido(wake_nucleo.repo_arg(argv[1])))
        return 0
    if len(argv) == 2 and argv[0] == "--sweep":
        omitido = sweep_completo(wake_nucleo.repo_arg(argv[1]))
        if omitido:
            print("\n".join(omitido))
        return 0
    if len(argv) == 2 and argv[0] == "--sweep-kick":
        root = os.path.abspath(wake_nucleo.mailbox_root(argv[1]))
        print("\n".join(sweep_kick(root)))
        return 0
    if len(argv) in (2, 3) and argv[0] == "--reap":
        en_seco = len(argv) == 3 and argv[2] == "--en-seco"
        if len(argv) == 3 and not en_seco:
            print("uso: wake.py --reap <repo> [--en-seco]", file=sys.stderr)
            return 2
        t0 = costo_fondo.ahora_ms()
        # DESTINO (REAP-COSTO): la instancia líder puede ser un worktree; el
        # reap corre siempre en el checkout principal que declara este buzón.
        root = wake_nucleo.mailbox_root(argv[1])
        repo = repo_principal(argv[1], root)
        root = wake_nucleo.mailbox_root(repo)
        # LANZAR-LIDER: un solo --reap por buzón y por minuto. Sin liderazgo se
        # omite antes de tocar ningún candado (el plugin ya filtra sin lanzar
        # procesos; esto cubre la invocación a mano).
        if not barrido_lider.soy_lider(root):
            msg = "no es líder, se omite este reap"
            wake_nucleo.log(root, "reap", msg)
            costo_fondo.anotar("reap", root, t0, "omitido: no-lider")
            print(msg)
            return 0
        candado = wake_nucleo._reap_try_lock(repo)
        if candado is None:
            msg = "otro reap en curso, se omite este reap"
            wake_nucleo.log(root, "reap", msg)
            costo_fondo.anotar("reap", root, t0, "omitido: otro-reap")
            print(msg)
            return 0
        try:
            if not en_seco and not _reap_debe_correr(root):
                msg = costo_fondo.texto_intervalo()
                wake_nucleo.log(root, "reap", msg)
                costo_fondo.anotar("reap", root, t0, "omitido: intervalo")
                print(msg)
                return 0
            def correr():
                # Candado M-242: la única llamada viva a vigilar_turnos sigue
                # siendo vigilar.ciclo, aquí, después de _reap_try_lock.
                h = _puerto(root, DB)
                vigilar.ciclo(
                    h, root, en_seco=en_seco,
                    entregar=lambda sid, buzon: run(root, buzon),
                    propios=[("pty", lambda: _puerto_mod().vigilar_pty(repo, en_seco=en_seco))])

            resultado = ciclo_incremental(repo, root, correr, db_path=DB, en_seco=en_seco)
            costo_fondo.anotar("reap", root, t0, "hizo")
            if en_seco:
                print(f"reap en seco: {resultado['duracion_s']:.1f} s")
        except Exception:
            costo_fondo.anotar("reap", root, t0, "error")
            raise
        finally:
            candado.close()
        return 0
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    root, pm = wake_nucleo.mailbox_root(argv[0]), argv[1]
    inbox.path_of(root, pm)  # validates the name
    t0 = costo_fondo.ahora_ms()
    linea = run(root, pm)
    costo_fondo.anotar("despertar", root, t0, costo_fondo.clasificar(linea))
    print(linea)
    return 0

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
