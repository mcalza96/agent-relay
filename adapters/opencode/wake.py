#!/usr/bin/env python3
"""Wake an idle opencode PM when its mailbox gets a message (see references/inbox.md).

    wake.py inbox/ PM-ui         run by the opencode plugin (inbox.js) when a mailbox changes
    wake.py --sweep <repo>       run every few minutes (launchd/cron): nudges idle PMs, and reaps
                                 the repo's stale worktrees and idle agent postgres; reports open PR HEADs to PO
    wake.py --reap <repo>        run every minute by inbox.js: tells each PM that a dev of theirs
                                 finished, unless the dev already wrote to them (reap_finished)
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
  session from being flooded: a busy session gets nothing; when it stops, one turn carries every
  unread message, including those that arrived while it worked.
- One waker per PM at a time (a lock). It loops while new unread ids keep arriving, and never wakes
  for an id an earlier wake already announced (the log says which): a PM that read a message and
  is waiting on someone is left alone, and acks, which also change the mailbox, wake nobody.
- No session found, a session busy for more than the wait (umbrales), or no unread left: it logs and
  stops. `inbox.py check` still catches what nobody read.

- A session whose last turn ended in an error (`outcome: failed` in opencode) is reported to the PO's
  mailbox, once per failed turn, and the sweep stops nudging it. Why: on 2026-11-02 two PMs had
  failed every wake for hours (the provider rejected their history with a 400) while the log said
  "woke" and "nudged", and 11 messages sat unread with nobody knowing.

- No mailbox waits on a timer: an idle session wakes at once, whatever the tag. Why (owner,
  2026-11-05, «vamos» to «que le lleguen cuando esté detenido en vez de cada 2 minutos»): a
  120 s debounce kept an idle PO waiting; on 12:31 it sat stopped 79 s with M-1331 unread. It
  replaced D-282's 10-minute hold of avisos, which made PMs' [listo] wait 222 minutes in all on
  2026-11-04. The busy wait already batches what arrives during a turn.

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
import fcntl
import glob
import json
import os
from pathlib import Path
import re
import shutil
import signal
import sqlite3
import subprocess
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import archivo_sesiones  # noqa: E402
import archivar  # noqa: E402
import barrido  # noqa: E402
import barrido_lider  # noqa: E402
import focus  # noqa: E402
import candados  # noqa: E402
import cierre_auto  # noqa: E402
import gestion  # noqa: E402
import inbox  # noqa: E402
import pr_watch  # noqa: E402
import pm_sessions  # noqa: E402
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
addressee = inbox.destinatario  # la identidad vive en inbox.py; wake la reusa sin duplicarla
signers = inbox.firmantes
message_text = inbox.texto_usuario
plain = inbox.plain  # la normalización vive en inbox.py; wake la reusa sin duplicarla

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
    ident = (addressee(db, sid), signers(db, sid))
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
    if pm == "PO":
        # 2026-11-13..16: el PO caído se avisaba a sí mismo; cada aviso lo despertaba, el turno
        # volvía a fallar y dejó 673 «PO no responde» en su buzón. Queda en el log, nada más.
        return mark
    unread = [m.id for m in inbox.messages(root, pm) if m.unread]
    inbox.send(root, "PO", "barrido",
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

# What `git commit` prints on success: "[main 4c60886a] subject". Only that line names a commit
# the session made; any other hex in the session (git log, a pasted diff, a timestamp) does not.
COMMIT_LINE = re.compile(r"^\s*\[[^\]\s]+ ([0-9a-f]{7,40})\]", re.MULTILINE)
GIT_COMMIT = re.compile(r"\bgit\b[^|;&\n]*\bcommit\b")  # also `git -C <repo> commit`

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

def _last_idle_outcome(db: sqlite3.Connection, sid: str) -> str | None:
    row = db.execute("select data from session_message where session_id = ? and type = 'idle'"
                     " order by time_created desc limit 1", (sid,)).fetchone()
    if not row:
        return None
    try:
        data = json.loads(row[0])
    except ValueError:
        return None
    if isinstance(data, dict):
        return data.get("outcome")
    return None

# Tope aprobado por el dueño 2026-11-18 (M-52, EJEC-0G): un job en segundo plano sin
# cierre ni actividad nueva más allá de esto se da por colgado y el aviso procede.
# Fundamento: suites medidas 109-192 s; los falsos avisos cayeron con idle <1-4 min;
# 30 min ≈ 9× la suite más larga y 6 ciclos del barrido (ver umbrales.job_tope_ms).

def _job_pendiente(db: sqlite3.Connection, sid: str) -> tuple[str, int] | None:
    """(jobID, última actividad del job en ms) si la sesión lanzó un job en segundo plano
    sin su synthetic de cierre; None si no hay nada pendiente.

    Puntas (misma base, tabla session_message, campo data en JSON):
    - lanzamiento: type='assistant', content[] con type='tool' y state.metadata.shellID;
    - cierre: type='synthetic' con metadata.jobID (state completed/cancelled/error).
    Sin cierre, un idle con outcome succeeded es una pausa esperando la suite, no un final
    (2026-11-18: 13 falsos «terminó sin commit» con suites en fondo; el guard empuja todo
    lo largo a segundo plano).
    """
    lanzados: dict[str, int] = {}
    cerrados: set[str] = set()
    ultima: dict[str, int] = {}
    try:
        rows = db.execute(
            "select type, time_created, data from session_message where session_id = ?"
            " and (data like '%shellID%' or data like '%jobID%')", (sid,)).fetchall()
    except sqlite3.OperationalError:
        return None
    for tipo, creado, data in rows:
        try:
            d = json.loads(data)
        except (ValueError, TypeError):
            continue
        if not isinstance(d, dict):
            continue
        if tipo == "assistant":
            content = d.get("content")
            if not isinstance(content, list):
                continue
            for part in content:
                if not isinstance(part, dict) or part.get("type") != "tool":
                    continue
                state = part.get("state")
                md = state.get("metadata") if isinstance(state, dict) else None
                job = md.get("shellID") if isinstance(md, dict) else None
                if isinstance(job, str) and job:
                    if job not in lanzados:
                        lanzados[job] = creado
                    ultima[job] = max(ultima.get(job, creado), creado)
        elif tipo == "synthetic":
            md = d.get("metadata")
            job = md.get("jobID") if isinstance(md, dict) else None
            if isinstance(job, str) and job:
                cerrados.add(job)
                ultima[job] = max(ultima.get(job, creado), creado)
    for job, primero in lanzados.items():
        if job not in cerrados:
            return job, ultima.get(job, primero)
    return None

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
        pm = addressee(db, sid)
        if pm and (pm.startswith("PM-") or pm == "PO"):
            return pm
    except Exception:
        pass
    # 3) parent
    if parent_id:
        try:
            pm2 = addressee(db, parent_id)
            if pm2 and (pm2.startswith("PM-") or pm2 == "PO"):
                return pm2
        except Exception:
            pass
        # fallback: parent may be a dev too, try its parent recursively? busca por title en STATUS
        # si parent no tiene PM, busca el PM del ticket en STATUS

    # 4) signers
    try:
        s = signers(db, sid)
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
    return "PO"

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
    """Ids de PMs reemplazados que `reap_borrados` todavía puede borrar.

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
    PM reemplazados con huella en el registro o su archivo que `reap_borrados`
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


def reap_finished(repo: str, db_path: str = DB) -> list[str]:
    """Le avisa al PM cuando un dev suyo termina bien (succeeded), salvo que el dev ya le haya
    escrito con `inbox.py send --to <PM>`: el PM no depende de que el dev se acuerde.

    Solo sesiones de inbox/.lanzar/log que terminaron hace menos de la ventana
    (umbrales.recent_ms). El aviso es un
    [encargo] firmado `lanzador` que dice «terminó y entregó sin avisarte» (hay commit, fila en
    reported o artefacto) o «terminó sin entregar»,
    con los commits que la sesión hizo y si la fila está en reported. Un solo aviso por sesión
    (dedup .aviso-dev con flock). No edita STATUS. Corre cada minuto
    desde el plugin inbox.js (`wake.py --reap`) y cada 15 min desde el barrido.
    """
    root = gestion.inbox_root(repo)  # the app repo: its commits are where the candados live
    if not os.path.exists(db_path) or not os.path.isdir(root):  # a stale root: never recreate it
        return []
    aviso_path = os.path.join(root, ".lanzar", ".aviso-dev")
    os.makedirs(os.path.dirname(aviso_path), exist_ok=True)
    done: list[str] = []
    # filtros solo lanzar/log y ventana
    log_sids = wake_nucleo._load_log_sids(root)
    u = umbrales.leer(root)
    now_ms = umbrales.ahora_ms()
    # 1) recolecta candidatos fuera del lock (DB)
    candidates: list[tuple[str, str | None, str | None, int | None]] = []  # (sid, title, parent_id, idle)
    try:
        db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    except Exception:
        return []
    try:
        try:
            rows = db.execute("select id, parent_id, title, time_busy, time_idle from session_v2").fetchall()
        except sqlite3.OperationalError:
            rows = db.execute("select id, parent_id, time_busy, time_idle from session_v2").fetchall()
            rows = [(r[0], r[1], None, r[2], r[3]) for r in rows]
        for sid, parent_id, title, busy, idle in rows:
            try:
                if (busy or 0) >= (idle or 0):
                    continue
            except Exception:
                continue
            if not wake_nucleo._is_dev(parent_id, title):
                continue
            if not idle or now_ms - idle > u["recent_ms"]:  # old news: the check runs every minute
                continue
            # El registro del buzón prueba pertenencia al repo; sin él no se consulta historial.
            if sid not in log_sids:
                continue
            out = _last_idle_outcome(db, sid)
            if out != "succeeded":
                continue
            candidates.append((sid, title, parent_id, idle))
    finally:
        try:
            db.close()
        except Exception:
            pass
    if not candidates:
        return []
    # 2) dedup con flock y envío — verifica entrega por script
    try:
        db2 = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    except Exception:
        return []
    try:
        with open(aviso_path, "a+", encoding="utf-8") as af:
            try:
                fcntl.flock(af, fcntl.LOCK_EX)
            except Exception:
                pass
            af.seek(0)
            seen = {line.strip() for line in af if line.strip()}
            for sid, title, parent_id, idle in candidates:
                if sid in seen:
                    continue
                pend = _job_pendiente(db2, sid)
                if pend is not None:
                    job, ultima_job = pend
                    if now_ms - (ultima_job or 0) <= u["job_tope_ms"]:
                        continue  # espera su suite en segundo plano: no avisar, y no marcar visto
                    colgado = (f" Job {job} sin cierre hace {(now_ms - ultima_job) / umbrales.MS_POR_MIN:.0f} min"
                               f" (tope {u['job_tope_ms'] // umbrales.MS_POR_MIN} min): se da por colgado.")
                else:
                    colgado = ""
                pm = _resolve_pm(db2, root, sid, title, parent_id)
                ticket = wake_nucleo._ticket_from_title(title) or _ticket_from_prompt(db2, sid) or "?"
                entry = next((e for e in inbox.launch_records(root) if e.get("session") == sid), {})
                isolated = entry.get("isolation") == 1
                shas = wake_nucleo._managed_commits(root, entry) if isolated else _commits_of(db2, sid)
                touched = candados.removed(repo, shas)
                gate = (f" Candados tocados: {candados.summary(touched)} ({' '.join(sorted({c for c, _, _ in touched}))});"
                        " justifícalo en el reporte o pide el OK del dueño antes de cerrar (regla 4)."
                        ) if touched else ""
                dw = __import__('dev_worktree')
                if isolated and dw.lane(entry.get("gestion", ""), entry.get("ticket", "")) == dw.SOLO_LECTURA:
                    msg = (f"[encargo] {ticket} terminó (solo lectura): worktree: {entry.get('directory')} | "
                           f"pedido: {entry.get('id')} | session {sid}. Verifica el reporte en gestión y ciérralo sin merge: "
                           f"{dw.close_sin_merge_command(root, entry['id'])}. Luego mueve la fila con "
                           f"status.py marcar.{gate}")
                elif isolated:
                    what = "terminó con commit entregado" if shas else "terminó sin commit entregado"
                    msg = (f"[encargo] {ticket} {what}: commits {' '.join(shas) or '—'} | "
                           f"worktree: {entry.get('directory')} | pedido: {entry.get('id')} | session {sid}. "
                           f"Verifica la entrega, sube la rama y abre el PR para el PO. "
                           f"El PO presenta localhost y cambios al dueño; tras su merge apaga el preview "
                           f"y ejecuta: {dw.close_command(root, entry['id'])}. Registra su evidencia "
                           f"antes de marcar closed (references/pr-preview.md).{gate}")
                elif _has_inbox_send(db2, sid, pm):  # the dev told its PM itself
                    msg = f"[encargo] {ticket}: session {sid}.{gate}" if touched else None
                else:
                    known = ticket if ticket != "?" else None
                    delivered = bool(shas) or _has_delivery_evidence(db2, sid, known, repo, root)
                    reported_txt = "sí" if wake_nucleo._is_reported(known, repo) else "no"
                    # "terminó sin entregar" is not "murió sin reportar" (failed)
                    what = "terminó y entregó sin avisarte" if delivered else "terminó sin entregar"
                    msg = (f"[encargo] {ticket} {what}: commits {' '.join(shas) or '—'} | "
                           f"reported: {reported_txt} | session {sid}. Verifica y cierra o devuelve.{gate}")
                if msg is None:
                    af.write(sid + "\n")
                    seen.add(sid)
                    continue
                if colgado:
                    msg += colgado
                try:
                    inbox.send(root, pm, "lanzador", msg)
                except Exception:
                    continue
                af.write(sid + "\n")
                af.flush()
                seen.add(sid)
                done.append(f"{pm} {sid} {ticket}: aviso lanzador")
            try:
                af.flush()
            except Exception:
                pass
            try:
                fcntl.flock(af, fcntl.LOCK_UN)
            except Exception:
                pass
    finally:
        try:
            db2.close()
        except Exception:
            pass
    return done

# VIGILANTE-TURNOS (dueño 2026-11-19 M-721, OK claude M-1): un turno dev
# busy sin actualización de ninguna parte más allá de
# dp_turno_sin_tokens_s se corta con `session.interrupt` y se reintenta
# una vez con un mensaje de continuación; el segundo cuelgue avisa
# [bloqueo] al PM sin reintentar. Corte verificado en runtime con opencode
# v2.3.0: interrupt responde {"interrupted": true}, la sesión queda idle
# con outcome interrupted y el prompt de continuación termina succeeded.
# Una tool en running no es un cuelgue (el reloj va desde el último
# time_updated, no desde time_created) y nunca se toca una sesión
# registrada de PM/PO. Cada reap vigila solo los devs lanzados en su
# propio buzón (.lanzar/log); el conteo de cortes sale del log, sin
# estado aparte.
VIGILANTE_CONTINUA = ("Vigilante de turnos: tu turno llevaba {min} min sin tokens nuevos "
                      "y fue interrumpido para no quemar el ticket. Continúa exactamente "
                      "desde donde quedaste, sin repetir trabajo ya hecho.")

def interrumpir_turno(sid: str):
    """Corta el turno en curso de la sesión (verificado en runtime)."""
    return pm_sessions.api(opencode(), "session.interrupt", sid)

def _ultima_actualizacion(db: sqlite3.Connection, sid: str):
    """max(time_updated) de los mensajes en ms, o None sin reloj que medir.

    Los tokens en curso actualizan la fila (time_updated avanza tras
    time_created), así que esto mide flujo real y no creación de mensajes.
    """
    try:
        row = db.execute("select max(time_updated) from session_message where session_id = ?",
                         (sid,)).fetchone()
    except sqlite3.OperationalError:
        return None
    return row[0] if row and row[0] is not None else None

def _herramienta_corriendo(db: sqlite3.Connection, sid: str) -> bool:
    """La última parte del turno es una tool en running: algo legítimo
    (suite, gate) sigue en curso y el modelo no está colgado."""
    try:
        row = db.execute("select data from session_message where session_id = ? and type = 'assistant'"
                         " order by time_updated desc limit 1", (sid,)).fetchone()
    except sqlite3.OperationalError:
        return False
    if not row:
        return False
    try:
        content = json.loads(row[0]).get("content")
    except (ValueError, AttributeError):
        return False
    if not isinstance(content, list) or not content:
        return False
    last = content[-1]
    return (isinstance(last, dict) and last.get("type") == "tool"
            and isinstance(last.get("state"), dict) and last["state"].get("status") == "running")

def vigilar_turnos(repo: str, db_path: str = DB, en_seco: bool = False,
                   interrumpir=None, continuar=None) -> list[str]:
    """Corta turnos dev colgados: busy sin actualización de ninguna parte
    más allá de dp_turno_sin_tokens_s. Primer cuelgue: interrupt + 1
    reintento con continuación; segundo: [bloqueo] al PM sin reintentar.
    Solo devs lanzados en este buzón (nunca PM/PO) y nunca con una tool en
    running. Cada corte queda en .vigilante-turnos.log."""
    root = gestion.inbox_root(repo)
    umbral = umbrales.leer(root)["dp_turno_sin_tokens_s"]
    ahora = umbrales.ahora_ms()
    if interrumpir is None:
        interrumpir = interrumpir_turno
    if continuar is None:
        continuar = send_prompt
    try:
        protegidas = {e.get("id") for e in pm_sessions.registry(root).values()
                      if isinstance(e, dict) and e.get("id")}
    except Exception:
        protegidas = set()
    lanzados = wake_nucleo._load_log_sids(root)
    if not lanzados or not os.path.exists(db_path) or not os.path.isdir(root):
        return []
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        cands: list[tuple[str, str, float]] = []
        for sid in sorted(lanzados):
            if sid in protegidas:
                continue  # sesión registrada de PM/PO: nunca se toca
            try:
                row = db.execute("select parent_id, title, time_busy, time_idle from session_v2"
                                 " where id = ?", (sid,)).fetchone()
            except sqlite3.OperationalError:
                row = db.execute("select parent_id, time_busy, time_idle from session_v2"
                                 " where id = ?", (sid,)).fetchone()
                row = (row[0], None, row[1], row[2]) if row else None
            if not row:
                continue
            parent, title, b, i = row
            if (b or 0) <= (i or 0):
                continue  # idle: nada colgado
            ultima = _ultima_actualizacion(db, sid)
            if ultima is None:
                continue  # sin reloj que medir
            sin_s = (ahora - ultima) / umbrales.MS_POR_SEG
            if sin_s <= umbral:
                continue  # tokens fluyendo
            if _herramienta_corriendo(db, sid):
                continue  # una tool legítima sigue en curso
            cands.append((sid, _resolve_pm(db, root, sid, title, parent), sin_s))
    finally:
        try:
            db.close()
        except Exception:
            pass
    lines: list[str] = []
    for sid, pm, sin_s in cands:
        minutos = round(sin_s / umbrales.SEG_POR_MIN)
        previa = wake_nucleo._accion_previa(root, sid)
        if previa == "bloqueo":
            continue  # ya avisado: sin spam de [bloqueo]
        if previa is None:
            if en_seco:
                lines.append(f"cortaría {sid} ({pm}): turno dev sin tokens {minutos} min, primer cuelgue")
                continue
            try:
                res = interrumpir(sid)
            except Exception as e:
                lines.append(f"corte falló {sid}: {e}")
                continue
            try:
                continuar(sid, VIGILANTE_CONTINUA.format(min=minutos))
                detalle = f"corte ok ({res}), reintento enviado"
            except Exception as e:
                detalle = f"corte ok ({res}), reintento falló: {e}"
            wake_nucleo._registrar_vigilante(root, sid, sin_s, "corte", detalle)
            lines.append(f"{pm} {sid}: turno dev cortado sin tokens {minutos} min, reintento enviado")
        else:  # previa == "corte": el reintento también se colgó
            if en_seco:
                lines.append(f"bloquearía {sid} ({pm}): segundo cuelgue sin tokens {minutos} min")
                continue
            try:
                inbox.send(root, pm, "vigilante",
                           f"[bloqueo] {sid}: turno dev colgado otra vez sin tokens nuevos "
                           f"({minutos} min desde la última actualización, tras 1 corte y 1 reintento). "
                           f"Revisa la sesión o reasígnala; no hay tercer intento.")
            except Exception as e:
                lines.append(f"bloqueo falló {sid}: {e}")
                continue
            wake_nucleo._registrar_vigilante(root, sid, sin_s, "bloqueo", "segundo cuelgue, sin reintento")
            lines.append(f"{pm} {sid}: segundo cuelgue sin tokens {minutos} min, [bloqueo] sin reintento")
    return lines

# TURNO-TRABADO (c, 2026-11-20) + TURNO-TRABADO-B (M-94/M-95, dueño
# M-1333 corregida por M-1338): un busy de más de busy_largo_min
# (umbrales.json, 20) con una tool en `running` NO se aborta (el umbral de
# aborto lo decide el dueño): se avisa a PO y a claude por buzón con el
# tool y el tiempo. Caso M-61: la sesión PM-ejecutable quedó en `running`
# con `question` sin que `inbox check` marcara atasco. Un aviso por
# sesión/tool/inicio (la marca lleva el inicio del tool: un cuelgue nuevo
# rearma el aviso). Sin session.abort ni interrupt: solo aviso.
BUSY_LARGO_MARCA = ".busy-largo-avisado"

def _tool_en_running(db: sqlite3.Connection, sid: str) -> tuple:
    """(tool, inicio_ms) si el último turno es una tool en running, si no (None, None)."""
    try:
        row = db.execute("select time_created, data from session_message where session_id = ?"
                         " and type = 'assistant' order by time_created desc limit 1",
                         (sid,)).fetchone()
    except sqlite3.OperationalError:
        return None, None
    if not row:
        return None, None
    creado, data = row
    try:
        content = json.loads(data).get("content")
    except (ValueError, AttributeError):
        return None, None
    if not isinstance(content, list) or not content:
        return None, None
    last = content[-1]
    if not (isinstance(last, dict) and last.get("type") == "tool"
            and isinstance(last.get("state"), dict)
            and last["state"].get("status") == "running"):
        return None, None
    tool = last.get("tool") or last.get("name")
    if not isinstance(tool, str) or not tool:
        entrada = last["state"].get("input")
        cmd = entrada.get("command") if isinstance(entrada, dict) else None
        tool = str(cmd)[:60] if cmd else "desconocida"
    return tool, creado

def avisar_busy_largo(repo: str, db_path: str = DB, en_seco: bool = False,
                      ahora_ms: int | None = None) -> list[str]:
    """Avisa a PO y a claude por buzón de cada sesión busy con una tool en
    `running` más de busy_largo_min (umbrales.json, dueño M-1333/M-1338),
    sin abortar ni cortar nada.

    Cubre sesiones dev y PM/PO con cualquier tool (incluida `question`:
    mientras el aborto (b) espera el OK del dueño, el busy largo avisa).
    Corre en --reap bajo _reap_try_lock; en seco solo anuncia, sin escribir
    ni podar. Cada aviso
    queda en .wakes.log vía quien lo llama (igual que vigilante/pty).
    En la misma pasada poda las claves de sesiones que ya no estén busy
    (o ya no existan): la marca no crece sin límite y una sesión que deja
    busy re-avisa si vuelve a colgarse. La sesión aún busy con el mismo
    cuelgue conserva su clave y NO re-avisa."""
    root = gestion.inbox_root(repo)
    if not os.path.exists(db_path) or not os.path.isdir(root):
        return []
    ahora = umbrales.ahora_ms() if ahora_ms is None else ahora_ms
    tope = umbrales.leer(root)["busy_largo_min"]
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        try:
            rows = db.execute("select id, parent_id, title, time_busy, time_idle"
                              " from session_v2").fetchall()
        except sqlite3.OperationalError:
            rows = db.execute("select id, parent_id, time_busy, time_idle"
                              " from session_v2").fetchall()
            rows = [(r[0], r[1], None, r[2], r[3]) for r in rows]
        cands: list[tuple] = []
        busy_sids: set[str] = set()
        for sid, parent, title, b, i in rows:
            if (b or 0) <= (i or 0):
                continue  # idle: nada trabado
            busy_sids.add(sid)
            tool, inicio = _tool_en_running(db, sid)
            if tool is None or inicio is None:
                continue
            mins = (ahora - inicio) / umbrales.MS_POR_MIN
            if mins < tope:
                continue
            try:
                pm = _resolve_pm(db, root, sid, title, parent)
            except Exception:
                pm = "?"
            cands.append((sid, pm, tool, inicio, mins))
    finally:
        try:
            db.close()
        except Exception:
            pass
    try:
        with open(os.path.join(root, BUSY_LARGO_MARCA), encoding="utf-8") as f:
            vistas = {line.strip() for line in f if line.strip()}
    except FileNotFoundError:
        vistas = set()
    podadas = {k for k in vistas if k.split(" ", 1)[0] not in busy_sids}
    if podadas and not en_seco:
        vistas -= podadas
    lines: list[str] = []
    nuevas: list[str] = []
    for sid, pm, tool, inicio, mins in sorted(cands):
        clave = f"{sid} {tool} {inicio}"
        if clave in vistas:
            continue
        texto = (f"[bloqueo] {sid} ({pm}): tool {tool} en running hace {mins:.0f} min"
                 f" (>{tope} min), el turno sigue busy. No se aborta:"
                 " revisa la sesión.")
        if en_seco:
            lines.append(f"avisaría {sid} ({pm}): tool {tool} en running"
                         f" hace {mins:.0f} min, sin abortar")
            continue
        try:
            inbox.send(root, "PO", "barrido", texto)
        except Exception as e:
            lines.append(f"aviso falló {sid} (PO): {e}")
            continue
        try:
            inbox.send(root, "claude", "barrido", texto)
        except Exception as e:
            lines.append(f"aviso falló {sid} (claude): {e}")
            continue
        nuevas.append(clave)
        vistas.add(clave)
        lines.append(f"{sid} ({pm}): tool {tool} en running hace {mins:.0f} min,"
                     " avisado a PO y claude sin abortar")
    if not en_seco and (nuevas or podadas):
        try:
            with open(os.path.join(root, BUSY_LARGO_MARCA), "w", encoding="utf-8") as f:
                for clave in sorted(vistas):
                    f.write(clave + "\n")
        except OSError:
            pass
    return lines

# TURNO-TRABADO-B (dueño M-1315, OK b + dato M-93(2)): un `question`
# colgado es un form (M-68: en esta versión de opencode no existe
# `session.abort`). El barrido lista los forms abiertos POR SESIÓN
# (GET /api/session/<sid>/form sobre cada sesión busy: GET /api/form solo
# lista el directorio del llamante y un question en otro directorio quedaría
# colgado) y cancela con DELETE /api/session/<sid>/form/<formID>
# (`session.form.cancel`) los de metadata.kind == question con +5 min.
# Solo cancela el form: nunca interrumpe el turno (sin `session.interrupt`).
# Después el wake entrega los no leídos y avisa por buzón a PO y claude
# (sesión, buzón, título, minutos). Solo sesiones dev o PM registrada:
# dueño/claude no se tocan y rol irresoluble no cancela y avisa.
FORM_TOPE_MIN = 5
FORM_MARCA = ".form-colgado-avisado"

def _forms_abiertos(sid: str, listar=None):
    """Forms abiertos de la sesión (GET /api/session/<sid>/form)."""
    if listar is not None:
        return listar(sid)
    return pm_sessions.api(opencode(), "session.form.list", sid)

def _form_cancelar(sid: str, form_id: str, cancelar=None):
    """Cancela el form (DELETE /api/session/<sid>/form/<formID>)."""
    if cancelar is not None:
        return cancelar(sid, form_id)
    return pm_sessions.api(opencode(), "session.form.cancel", sid,
                           params={"formID": form_id})

def barrer_forms_colgados(repo: str, db_path: str = DB, en_seco: bool = False,
                          ahora_ms: int | None = None, listar=None,
                          cancelar=None, entregar=None) -> list[str]:
    """Cancela forms `question` colgados (+FORM_TOPE_MIN min) sin cortar el
    turno, entrega los no leídos y avisa a PO y claude.

    Por cada sesión busy lista sus forms (M-93(2): sin filtrar por
    directorio, que el form puede vivir en otro) y cancela los de
    metadata.kind == question con más de 5 min. Solo devs y sesiones PM
    registradas; dueño/claude o rol irresoluble no se cancela y se avisa.
    `listar`/`cancelar` son dobles de las llamadas HTTP (protocolo M-49);
    `entregar` dobla al wake (por defecto run: entrega los no leídos del
    buzón). Corre en --reap; en seco solo anuncia. Sin session.interrupt.
    """
    root = gestion.inbox_root(repo)
    if not os.path.exists(db_path) or not os.path.isdir(root):
        return []
    ahora = umbrales.ahora_ms() if ahora_ms is None else ahora_ms
    if entregar is None:
        entregar = run
    try:
        registradas = {e.get("id"): pm for pm, e in pm_sessions.registry(root).items()
                       if pm.startswith("PM-") and isinstance(e, dict) and e.get("id")}
    except Exception:
        registradas = {}
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        try:
            filas = db.execute("select id, parent_id, title, time_busy, time_idle"
                               " from session_v2").fetchall()
        except sqlite3.OperationalError:
            filas = db.execute("select id, parent_id, time_busy, time_idle"
                               " from session_v2").fetchall()
            filas = [(r[0], r[1], None, r[2], r[3]) for r in filas]
        candidatas: list[tuple] = []
        for sid, parent, titulo, b, i in filas:
            if (b or 0) <= (i or 0):
                continue  # idle: nada colgado
            try:
                forms = _forms_abiertos(sid, listar) or []
            except Exception as e:
                candidatas.append((sid, parent, titulo, None, f"listar falló: {e}"))
                continue
            _, inicio_tool = _tool_en_running(db, sid)
            for form in forms:
                if wake_nucleo._form_kind(form) != "question":
                    continue
                fid = form.get("id") if isinstance(form, dict) else None
                if not fid:
                    continue
                inicio = inicio_tool
                if inicio is None:
                    continue  # sin reloj no se prueba el tope de 5 min
                mins = (ahora - inicio) / umbrales.MS_POR_MIN
                if mins < FORM_TOPE_MIN:
                    continue
                candidatas.append((sid, parent, titulo, (fid, mins), None))
        if not candidatas:
            return []
        try:
            with open(os.path.join(root, FORM_MARCA), encoding="utf-8") as f:
                vistas = {line.strip() for line in f if line.strip()}
        except FileNotFoundError:
            vistas = set()
        lines: list[str] = []
        nuevas: list[str] = []
        for sid, parent, titulo, hallazgo, error in candidatas:
            if error is not None:
                lines.append(f"{sid}: {error}")
                continue
            fid, mins = hallazgo
            if sid in registradas:
                buzon, gestionada = registradas[sid], True
            elif wake_nucleo._is_dev(parent, titulo):
                try:
                    buzon = _resolve_pm(db, root, sid, titulo, parent)
                except Exception:
                    buzon = "?"
                gestionada = True
            else:
                try:
                    buzon = _resolve_pm(db, root, sid, titulo, parent)
                except Exception:
                    buzon = "?"
                gestionada = False
            nomb = titulo or "sin título"
            if not gestionada:
                clave = f"sin-rol {sid} {fid}"
                if clave in vistas:
                    continue
                texto = (f"[bloqueo] {sid} ({buzon}/{nomb}): form {fid} kind=question hace"
                         f" {mins:.0f} min sin rol dev/PM resoluble, no se cancela: revisa la sesión.")
                if en_seco:
                    lines.append(f"avisaría {sid} ({buzon}): question hace {mins:.0f} min sin rol, sin cancelar")
                    continue
                try:
                    inbox.send(root, "PO", "barrido", texto)
                    inbox.send(root, "claude", "barrido", texto)
                except Exception as e:
                    lines.append(f"aviso falló {sid}: {e}")
                    continue
                nuevas.append(clave)
                vistas.add(clave)
                lines.append(f"{sid} ({buzon}): question hace {mins:.0f} min sin rol, avisado a PO y claude sin cancelar")
                continue
            clave = f"cancelado {sid} {fid}"
            if clave in vistas:
                continue
            if en_seco:
                lines.append(f"cancelaría {sid} ({buzon}): form {fid} question hace {mins:.0f} min, sin interrumpir")
                continue
            try:
                _form_cancelar(sid, fid, cancelar)
            except Exception as e:
                lines.append(f"cancelar falló {sid} {fid}: {e}")
                continue
            try:
                entregar(root, buzon)
            except Exception as e:
                lines.append(f"entrega falló {sid} ({buzon}): {e}")
                continue
            texto = (f"[bloqueo] {sid} ({buzon}/{nomb}): form {fid} kind=question hace"
                     f" {mins:.0f} min cancelado sin interrumpir el turno; no leídos entregados.")
            try:
                inbox.send(root, "PO", "barrido", texto)
                inbox.send(root, "claude", "barrido", texto)
            except Exception as e:
                lines.append(f"aviso falló {sid} (PO/claude): {e}")
                continue
            nuevas.append(clave)
            vistas.add(clave)
            lines.append(f"{sid} ({buzon}): form {fid} question hace {mins:.0f} min cancelado,"
                         " no leídos entregados y avisado a PO y claude")
        if nuevas and not en_seco:
            try:
                with open(os.path.join(root, FORM_MARCA), "a", encoding="utf-8") as f:
                    for clave in nuevas:
                        f.write(clave + "\n")
            except OSError:
                pass
    finally:
        try:
            db.close()
        except Exception:
            pass
    return lines

# ZOMBIS-PTY (dueno 2026-11-20 via claude M-833/PO M-252): el daemon externo
# `opencode-pty daemon` no recoge a sus hijos (medido ~4-10 zombis/min, pico
# 2145 -> fork failed). Regla del dueno (claude M-1/M-2 en dev-ZOMBIS-PTY):
# con >=800 zombis y 0 hijos vivos, SIGTERM (opencode lo levanta a demanda,
# verificado: el servicio es del dia 19 y el daemon nacio hoy a las 10:12);
# con hijos vivos no se toca; a >=1800 con vivos, un [bloqueo] al PO.
# Corre en --reap (cada minuto), sin daemon ni launchd nuevo.

def _ultima_actividad(db: sqlite3.Connection, sid: str):
    """max(time_created) de session_message en ms, o None si la sesión no tiene mensajes.

    session_v2.time_updated no sirve: se mueve sin mensajes (el 2026-11-11 una sesión
    figuraba actualizada en junio con su último mensaje de marzo)."""
    row = db.execute("select max(time_created) from session_message where session_id = ?",
                     (sid,)).fetchone()
    return row[0] if row and row[0] is not None else None

def _activa_recientemente(db: sqlite3.Connection, sid: str, ahora_ms: float,
                         inactividad_min: float | None = None) -> bool:
    """Si la sesión tuvo actividad en la ventana (umbrales.inactividad_min): ante la duda
    no se borra. Único lugar donde el borrado mira inactividad; lo usan devs, PMs
    reemplazados y sus hijos."""
    if inactividad_min is None:
        inactividad_min = umbrales.POR_DEFECTO["inactividad_min"]
    ultima = _ultima_actividad(db, sid)
    return ultima is not None and ahora_ms - ultima < inactividad_min * umbrales.MS_POR_MIN

def _dev_delete_candidates(db: sqlite3.Connection, root: str,
                           ahora_ms: float | None = None) -> list[tuple[str, str]]:
    """(sid, pm) de devs ya procesados por reap_finished, idle, lanzados como devs y sin
    actividad reciente.

    Solo devs con parent_id o registrados por lanzar.py: una sesión interactiva del dueño
    que nunca lanzó nada no se toca aunque comparta el registro.
    """
    if ahora_ms is None:
        ahora_ms = umbrales.ahora_ms()
    inactividad = umbrales.leer(root)["inactividad_min"]
    aviso = inbox.devs_procesados(root)
    if not aviso:
        return []
    lanzar = wake_nucleo._lanzar_sids(root)
    out: list[tuple[str, str]] = []
    for sid in sorted(aviso):
        try:
            row = db.execute("select parent_id, title, time_busy, time_idle from session_v2"
                             " where id = ?", (sid,)).fetchone()
        except sqlite3.OperationalError:
            row = db.execute("select parent_id, time_busy, time_idle from session_v2"
                             " where id = ?", (sid,)).fetchone()
            row = (row[0], None, row[1], row[2]) if row else None
        if not row:
            continue  # ya borrada o de otra base: nada que hacer
        parent, title, b, i = row
        if parent is None and sid not in lanzar:
            continue
        if (b or 0) > (i or 0):
            continue  # busy: alguien trabaja en ella
        if _activa_recientemente(db, sid, ahora_ms, inactividad):
            continue  # terminó y se procesó, pero lleva trabajo actualmente
        try:
            pm = _resolve_pm(db, root, sid, title, parent)
        except Exception:
            pm = "PO"
        out.append((sid, pm))
    return out

def _has_live_dev_child(db: sqlite3.Connection, old: str, aviso: set[str], lanzar: set[str],
                        ahora_ms: float | None = None,
                        inactividad_min: float | None = None) -> bool:
    """Si un dev hijo del PM viejo sigue corriendo, reap_finished aún no lo procesa o tuvo
    actividad en la ventana (umbrales.inactividad_min).

    Borrar al padre arrastra a sus hijas (`opencode session delete` borra en cascada),
    así que ante la duda no se borra.
    """
    if ahora_ms is None:
        ahora_ms = umbrales.ahora_ms()
    try:
        kids = db.execute("select id, parent_id, title from session_v2 where parent_id = ?",
                          (old,)).fetchall()
    except sqlite3.OperationalError:
        kids = [(r[0], r[1], None) for r in
                db.execute("select id, parent_id from session_v2 where parent_id = ?", (old,))]
    for cid, cparent, ctitle in kids:
        try:
            if busy(db, cid):
                return True
        except Exception:
            return True
        try:
            if _activa_recientemente(db, cid, ahora_ms, inactividad_min):
                return True
        except Exception:
            return True
        if cid in aviso:
            continue  # reap_finished ya lo procesó
        if wake_nucleo._is_dev(cparent, ctitle) or cid in lanzar:
            return True
    return False

def _pm_delete_candidates(db: sqlite3.Connection, root: str,
                          deadline: float | None = None,
                          ahora_ms: float | None = None) -> tuple[list[tuple[str, str, str]], bool]:
    """[(buzón, vieja, vigente)] de PMs reemplazados. Si no alcanzó a revisar todos los
    buzones retorna ([], False): sin el barrido completo no se prueba que una vieja no sea
    la vigente de otro buzón, y no se borra nada.

    Solo buzones de PM y PO: los buzones de dev o de otros runtimes no tienen PM vigente y
    sus lectores (revisiones ajenas) no son reemplazados de nada. Ninguna vieja se borra
    con actividad en la ventana (umbrales.inactividad_min), ni si alguno de sus devs la tuvo. La
    vigente de cada buzón (incluido PO) nunca entra en la lista: se excluye por ser la
    vigente de su propio buzón y, por en_uso, de cualquier otro.
    """
    if ahora_ms is None:
        ahora_ms = umbrales.ahora_ms()
    inactividad = umbrales.leer(root)["inactividad_min"]
    boxes = [pm for pm in inbox.mailboxes(root) if pm == "PO" or pm.startswith("PM-")]
    rows = _read_rows(db)
    ident: dict = {}
    todas: dict[str, list[str]] = {}
    for pm in boxes:
        if deadline is not None and time.monotonic() > deadline:
            return [], False
        todas[pm] = find_all_sessions(db, root, pm, _rows=rows, _ident=ident)
    vigentes = {pm: pm_sessions.current(db, root, plain(pm)) for pm in boxes}
    protegidas_o_programadas = set(vigentes.values())
    aviso = inbox.devs_procesados(root)
    lanzar = wake_nucleo._lanzar_sids(root)
    out: list[tuple[str, str, str]] = []
    for pm, sids in todas.items():
        nueva = vigentes.get(pm)
        if not nueva:
            continue
        for vieja in sids:
            if vieja in protegidas_o_programadas:
                continue  # está registrada en otro buzón o ya se programó su borrado
            try:
                if busy(db, vieja):
                    continue
            except Exception:
                continue
            try:
                if _activa_recientemente(db, vieja, ahora_ms, inactividad):
                    continue  # reemplazada, pero lleva trabajo actualmente
            except Exception:
                continue
            if _has_live_dev_child(db, vieja, aviso, lanzar, ahora_ms, inactividad):
                continue
            out.append((pm, vieja, nueva))
            protegidas_o_programadas.add(vieja)
    return out, True

def _borrar_sesion(sid: str, runner=None, archivo=archivo_sesiones.archivar,
                   db_path: str | None = None, root: str | None = None) -> None:
    """Borra la sesión después de archivarla (DREAM-F1: nunca se pierde una sesión sin archivo).

    Archiva primero con `archivo(db, raiz_gestion, sid)`; si archivar lanza, el
    `delete` real no se corre y `reap_borrados` registra «borrado falló» y sigue.
    `raiz_gestion` sale de `root` (<gestion>/inbox → <gestion>/.sesiones).
    """
    if root is None:
        raise RuntimeError(f"sin buzón no se archiva ni se borra {sid}")
    db_file = db_path or DB
    db = sqlite3.connect(f"file:{db_file}?mode=ro", uri=True)
    try:
        archivo(db, os.path.dirname(root), sid)
    finally:
        try:
            db.close()
        except Exception:
            pass
    if runner is not None:
        runner(sid)
        return
    r = subprocess.run([opencode(), "session", "delete", sid],
                       capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(((r.stderr or r.stdout) or f"exit {r.returncode}").strip())

def reap_borrados(repo: str, db_path: str = DB, en_seco: bool = False, delete=None,
                  budget: float = 30.0) -> list[str]:
    """Borra sesiones de opencode que ya cumplieron su función, después de reap_finished.

    - Devs one-shot ya procesados por reap_finished (están en .aviso-dev), idle y con
      parent_id o lanzados por lanzar.py.
    - PMs reemplazados: leyeron un buzón pero ya no son su vigente, sin devs hijos
      corriendo o sin procesar, y sin ser vigentes de otro buzón (incluido PO).
    - Nada con actividad en la ventana (umbrales.inactividad_min, minutos; ni la
      sesion misma ni, para un PM, alguno de sus devs hijos): no toca sesiones en uso.
    Cada borrado deja su línea en .wakes.log con id y motivo; un fallo se registra y no
    detiene el reap. Con en_seco solo imprime qué borraría, sin borrar ni registrar.
    """
    root = gestion.inbox_root(repo)
    if not os.path.exists(db_path) or not os.path.isdir(root):
        return []
    deadline = time.monotonic() + budget
    ahora_ms = umbrales.ahora_ms()  # una sola marca: devs y PMs se miden contra la misma hora
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        devs = _dev_delete_candidates(db, root, ahora_ms)
        pms, completo = _pm_delete_candidates(db, root, deadline=deadline, ahora_ms=ahora_ms)
    finally:
        try:
            db.close()
        except Exception:
            pass
    lines: list[str] = []
    candado = None
    if not en_seco:
        try:  # el reap corre cada minuto: un borrado largo no se encadena con el siguiente
            candado = open(os.path.join(root, ".borrados.lock"), "w")
            fcntl.flock(candado, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            candado.close()
            return ["otro borrado en curso, se omite este reap"]
        except OSError:
            candado = None
    try:
        for sid, pm in devs:
            if en_seco:
                lines.append(f"borraría dev {sid} ({pm}): dev terminado y procesado por reap_finished")
                continue
            try:
                _borrar_sesion(sid, runner=delete, db_path=db_path, root=root)
            except Exception as e:
                wake_nucleo.log(root, pm, f"borrado falló {sid} (dev terminado): {e}")
                lines.append(f"borrado falló {sid}: {e}")
                continue
            wake_nucleo.log(root, pm, f"borrada sesión {sid} (dev terminado)")
            lines.append(f"borrada {sid} (dev terminado)")
        if not completo:
            lines.append("reap detenido: supera el presupuesto de 30 s, quedan buzones sin revisar")
            return lines
        for pm, vieja, nueva in pms:
            if en_seco:
                lines.append(f"borraría PM {vieja} (buzón {pm}): PM reemplazado por {nueva}")
                continue
            try:
                with pm_sessions.locked(root):
                    records = pm_sessions.registry(root)
                    if (records.get(plain(pm), {}).get("id") != nueva
                            or any(record["id"] == vieja for record in records.values())):
                        continue
                    _borrar_sesion(vieja, runner=delete, db_path=db_path, root=root)
            except Exception as e:
                wake_nucleo.log(root, pm, f"borrado falló {vieja} (PM reemplazado por {nueva}): {e}")
                lines.append(f"borrado falló {vieja}: {e}")
                continue
            wake_nucleo.log(root, pm, f"borrada sesión {vieja} (PM reemplazado por {nueva})")
            lines.append(f"borrada {vieja} (PM reemplazado por {nueva})")
    finally:
        if candado is not None:
            candado.close()
    return lines

def sweep(repo: str, now: float | None = None, idle: float | None = None,
          stale: float | None = None, send=None) -> list[str]:
    """Nudge every idle PM once per idle stretch. Returns one decision per PM with a session."""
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
    # aviso de dev terminado, un solo punto que cubre 100% (barrido).
    try:
        done.extend(reap_finished(repo, DB))
    except Exception:
        pass
    # cierre automático de reported con commit ya en origin/main (dueño 2026-11-11).
    try:
        done.extend(cierre_auto.barrido(repo))
    except Exception:
        pass
    paused = inbox.pause(root)
    if paused and not paused["owner"] and wake_nucleo._once(root, f"pausa-sin-dueno {wake_nucleo._mtime(root, '.pausa')}"):
        inbox.send(root, "PO", "barrido", "[bloqueo] inbox/.pausa no dice quién la tiene: nadie "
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
                    inbox.send(root, "PO", "barrido",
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
    finally:
        db.close()
    # GitHub no escribe al buzón por sí solo. El barrido de 5 min recupera el aviso
    # aunque el PM haya abierto el PR y olvidado enviarlo al PO.
    for notice in pr_watch.scan(repo):
        wake_nucleo.log(root, "prs", notice)
        done.append(notice)
    if any(m.unread for m in inbox.messages(root, "PO")):
        with closing(sqlite3.connect(f"file:{DB}?mode=ro", uri=True)) as check:
            po = find_session(check, root, "PO")
            ready = po and not busy(check, po)
        if ready:
            # No retener el barrido esperando un turno. run conserva candado y dedup
            # normales; el watcher y el siguiente barrido atienden lo que llegue busy.
            done.append("PO " + run(root, "PO", wait=0, send=send))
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

def run(root: str, pm: str, wait: float | None = None, poll: float | None = None, send=None) -> str:
    """Wake pm's session while new unread ids arrive. Returns the last decision logged."""
    u = umbrales.leer(root)  # seconds to wait for a busy session before giving up
    if wait is None:
        wait = u["opencode_wait_s"]
    if poll is None:
        poll = u["opencode_poll_s"]
    if send is None:
        send = send_prompt
    with nucleo.candado_buzon(root, pm) as libre:
        if not libre:
            return "another waker is on it"
        db = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
        try:
            return _loop(db, root, pm, wait, poll, send)
        finally:
            db.close()

def _loop(db, root, pm, wait, poll, send) -> str:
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
        tras_entregar=tras,
        espera=wait, intervalo=poll, dormir=time.sleep, ahora=time.monotonic)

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
    marca = os.path.join(root, BARRIDO_MARCA)
    ahora = time.time()
    try:
        if ahora - os.path.getmtime(marca) < KICK_INTERVALO_S:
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
    for line in archivar.archive(repo, tables=False):
        wake_nucleo.log(root, "archivo", line)
        print(line)
    return []


def sweep_kick(root: str) -> list[str]:
    """Solo si este proceso es el líder; la cadencia la impone `sweep_completo`."""
    if not barrido_lider.soy_lider(root):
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
            print(msg)
            return 0
        candado = wake_nucleo._reap_try_lock(repo)
        if candado is None:
            msg = "otro reap en curso, se omite este reap"
            wake_nucleo.log(root, "reap", msg)
            print(msg)
            return 0
        try:
            if not en_seco and not _reap_debe_correr(root):
                msg = (f"reap omitido: intervalo de "
                       f"{umbrales.reap_intervalo_s // umbrales.SEG_POR_MIN} min sin evidencia "
                       f"de pasadas < 5 s en reap.jsonl")
                wake_nucleo.log(root, "reap", msg)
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
            if en_seco:
                print(f"reap en seco: {resultado['duracion_s']:.1f} s")
        finally:
            candado.close()
        return 0
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    root, pm = wake_nucleo.mailbox_root(argv[0]), argv[1]
    inbox.path_of(root, pm)  # validates the name
    print(run(root, pm))
    return 0

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
