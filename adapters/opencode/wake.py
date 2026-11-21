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

# Los umbrales de tiempo viven en scripts/umbrales.py (defaults globales) con
# ajuste por proyecto en <gestion>/umbrales.json; aqui solo se leen.
DB = os.environ.get("OPENCODE_DB", os.path.expanduser("~/.local/share/opencode/opencode.db"))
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
BARRIDO_INTERVALO_S = 300


def log_path(root: str) -> str:
    return nucleo.ruta_log(root)


def log(root: str, pm: str, what: str) -> None:
    nucleo.registrar(root, pm, what)


BLOQUEO_LOG = ".wake-bloqueos.log"


def _notify_po_bloqueo(root: str, pm: str, msgs: list, reason: str) -> None:
    """Una alerta por PM/mensaje. El lock cubre comprobar, entregar y marcar."""
    # Solo se escala lo que el PO puede resolver: el buzón de un PM sin sesión o atrasado. Ni el PO
    # (una alerta no genera otra sobre sí misma) ni buzones sin sesión opencode por diseño
    # (claude-code, pr-watch, devs ya cerrados): 2026-11-09..13 fueron 56 alertas de ruido.
    if pm == "PO" or not pm_sessions.managed(pm):
        return
    with open(os.path.join(root, BLOQUEO_LOG), "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        sent = {line.strip() for line in f}
        for m in msgs:
            key = f"{pm} {m.id}"
            if key in sent:
                continue
            try:
                inbox.send(root, "PO", "wake", f"[bloqueo] {pm} {m.id} {reason} ({m.sent}). "
                           "Revisa su sesión o reasigna el mensaje.")
            except Exception as e:
                log(root, pm, f"bloqueo PO failed {m.id}: {e}")
                continue  # un envío fallido sigue pendiente
            f.write(key + "\n")
            f.flush()
            sent.add(key)


def _stale_bloqueos(root: str, pm: str, msgs: list) -> None:
    now = datetime.datetime.now().astimezone()
    limite = umbrales.leer(root)["bloqueo_stale_min"]
    stale = [m for m in msgs if (inbox.age_hours(m.sent, now) or 0) * umbrales.MIN_POR_HORA > limite]
    if stale:
        _notify_po_bloqueo(root, pm, stale, f"sin leer >{limite}min")


commands = inbox.commands  # el parseo vive en inbox.py; wake lo reusa sin duplicarlo
addressee = inbox.destinatario  # la identidad vive en inbox.py; wake la reusa sin duplicarla
signers = inbox.firmantes
message_text = inbox.texto_usuario
plain = inbox.plain  # la normalización vive en inbox.py; wake la reusa sin duplicarla


def woken_ids(root: str, pm: str, sid: str) -> set[str]:
    """Ids que un despertar anterior ya anuncio a esta sesion. Delega en el nucleo."""
    return nucleo.ids_anunciados(root, pm, sid)


def repo_arg(arg: str) -> str:
    """--sweep and --reap take the app repo, never the mailbox: the mailbox may live in another repo
    (.scrum.toml), and from it there is no way back to the app whose commits and worktrees they check.
    2026-11-05: with the mailbox in portafolio-gestion, the candado alarm looked for app commits there
    and stayed silent, and the reap looked at the worktrees of the gestion repo."""
    repo = os.path.abspath(arg)
    if not os.path.exists(os.path.join(repo, ".git")):
        raise SystemExit(f"{arg}: not a repo (no .git); --sweep and --reap take the app repo")
    return repo


def mailbox_root(arg: str) -> str:
    """The mailbox folder for a CLI argument that is either the repo or the mailbox itself."""
    arg = os.path.abspath(arg)
    root = gestion.inbox_root(arg) if os.path.exists(os.path.join(arg, ".git")) else arg
    if not os.path.isdir(root):  # a stale path (an old plugin, a moved mailbox): stop, create nothing
        raise SystemExit(f"no existe el buzón {root}")
    return root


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
    if _rows is None:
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


def _mtime(root: str, name: str) -> int:
    try:
        return int(os.path.getmtime(os.path.join(root, name)))
    except OSError:
        return 0


def _once(root: str, key: str) -> bool:
    """True the first time key is seen (inbox/.barrido-once): one alert per idle stretch or pause."""
    path = os.path.join(root, ".barrido-once")
    with open(path, "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        if key in {line.strip() for line in f}:
            return False
        f.write(key + "\n")
    return True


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
        with open(log_path(root), encoding="utf-8") as f:
            if any(mark in line for line in f):
                return mark
    except FileNotFoundError:
        pass
    log(root, pm, f"{mark}: {failed[1]}")
    if pm == "PO":
        # 2026-11-13..16: el PO caído se avisaba a sí mismo; cada aviso lo despertaba, el turno
        # volvía a fallar y dejó 673 «PO no responde» en su buzón. Queda en el log, nada más.
        return mark
    unread = [m.id for m in inbox.messages(root, pm) if m.unread]
    inbox.send(root, "PO", "barrido",
               f"{pm} no responde: su sesión {sid} terminó su último turno con error ({failed[1]}). "
               f"Tiene {len(unread)} sin leer. Despertarla de nuevo falla igual: relánzalo en una "
               f"sesión registrada con wake.py --pm y --reemplazar {sid}.")
    return mark


def opencode() -> str:
    return shutil.which("opencode") or os.path.expanduser("~/.opencode/bin/opencode")


def prompt_text(row) -> str:
    """A stored user message as text, with its accents decoded: JSON escapes them."""
    try:
        return json.dumps(json.loads(row[0]), ensure_ascii=False) if row else ""
    except ValueError:
        return row[0]


def last_prompt(db: sqlite3.Connection, sid: str) -> str:
    return prompt_text(db.execute("select data from session_message where session_id = ?"
                                  " and type = 'user' order by time_created desc limit 1",
                                  (sid,)).fetchone())


def _ticket_from_title(title: str | None) -> str | None:
    if not title:
        return None
    m = re.search(r"dev\s+([\w-]+)", title, re.IGNORECASE)
    return m.group(1) if m else None


def _ticket_from_prompt(db: sqlite3.Connection, sid: str) -> str | None:
    row = db.execute("select data from session_message where session_id = ? and type = 'user'"
                     " order by time_created limit 1", (sid,)).fetchone()
    txt = message_text(row) if row else ""
    m = re.search(r"TO:\s*dev\s+([\w-]+)", txt, re.IGNORECASE)
    if m:
        return m.group(1)
    # fallback on raw prompt_text (json dumped)
    raw = prompt_text(row) if row else ""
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


def _is_dev(parent_id, title) -> bool:
    if parent_id is not None:
        return True
    if title and isinstance(title, str) and title.lower().lstrip().startswith("dev"):
        return True
    # también title LIKE 'dev %' (con espacio) ya cubierto
    return False


def _is_reported(ticket: str | None, repo: str) -> bool:
    if not ticket:
        return False
    # solo lectura, busca en epic-*/STATUS.md y STATUS*.md (gestion-aware)
    gr = gestion.raiz_gestion(repo)
    patterns = [os.path.join(gr, "epic-*", "STATUS.md"),
                os.path.join(gr, "epic-*", "STATUS-*.md")]
    for pat in patterns:
        for path in glob.glob(pat):
            try:
                with open(path, encoding="utf-8") as f:
                    for line in f:
                        if ticket in line and "reported" in line.lower():
                            return True
            except Exception:
                continue
    return False


def _load_log_sids(root: str) -> set[str]:
    """sids que pasaron por lanzar/log de este buzón. Sin log, ninguno: el reap de un proyecto
    nunca reclama devs de otro (2026-11-18: agent-relay, recién creado y sin log, avisó por dos
    devs de costos en su propio buzón)."""
    lp = os.path.join(root, ".lanzar", "log")
    try:
        with open(lp, encoding="utf-8") as f:
            sids = set()
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    e = json.loads(line)
                    sid = e.get("session")
                    if sid:
                        sids.add(sid)
                except Exception:
                    continue
            return sids
    except FileNotFoundError:
        return set()


def _load_log_expected(root: str) -> dict[str, str]:
    """expected por sid desde log (si lanzador lo anotó)."""
    lp = os.path.join(root, ".lanzar", "log")
    out: dict[str, str] = {}
    try:
        with open(lp, encoding="utf-8") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    e = json.loads(line)
                    sid = e.get("session")
                    exp = e.get("expected")
                    if sid and exp:
                        out[sid] = exp
                except Exception:
                    continue
    except FileNotFoundError:
        pass
    return out


def _expected_exists(expected: str | None, repo: str) -> bool:
    """verifica si el artefacto esperado existe (reporte/archivo)."""
    if not expected:
        return False
    gr = gestion.raiz_gestion(repo)
    # expected es relativo al repo (ej epic-x/reports/T-1.md)
    # permite patrón con * si viene de heurística
    if "*" in expected:
        return bool(glob.glob(os.path.join(gr, expected)))
    abs_path = os.path.join(gr, expected) if not os.path.isabs(expected) else expected
    if os.path.exists(abs_path):
        return True
    # fallback: glob por si es relativo sin epic específico
    return bool(glob.glob(os.path.join(gr, expected)))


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
    if _is_reported(ticket, repo):
        return True
    # 3) artefacto archivo: expected del log o reporte canónico
    log_expected = _load_log_expected(root)
    exp = log_expected.get(sid)
    if exp and _expected_exists(exp, repo):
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
    ticket = _ticket_from_title(title) or _ticket_from_prompt(db, sid)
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


def _managed_commits(root: str, entry: dict) -> list[str]:
    try:
        with open(os.path.join(root, ".lanzar", entry["id"] + ".delivery"), encoding="utf-8") as f:
            delivery = json.load(f)
        if any(delivery.get(key) != entry.get(key) for key in
               ("id", "project", "branch", "base", "gestion", "directory", "session")):
            return []
        sha = delivery["commit"]
        if not re.fullmatch(r"[0-9a-f]{40}", sha) or sha == entry["base"]:
            return []
        if subprocess.run(["git", "-C", entry["project"], "merge-base", "--is-ancestor", entry["base"], sha],
                          capture_output=True).returncode:
            return []
        result = subprocess.run(["git", "-C", entry["project"], "rev-list", f"{entry['base']}..{sha}"],
                                capture_output=True, text=True, check=True)
        return result.stdout.split()
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        return []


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
    log_sids = _load_log_sids(root)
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
            if not _is_dev(parent_id, title):
                continue
            out = _last_idle_outcome(db, sid)
            if out != "succeeded":
                continue
            if not idle or now_ms - idle > u["recent_ms"]:  # old news: the check runs every minute
                continue
            # solo sesiones de lanzar/log (si hay log, filtra)
            if sid not in log_sids:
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
                ticket = _ticket_from_title(title) or _ticket_from_prompt(db2, sid) or "?"
                entry = next((e for e in inbox.launch_records(root) if e.get("session") == sid), {})
                isolated = entry.get("isolation") == 1
                shas = _managed_commits(root, entry) if isolated else _commits_of(db2, sid)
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
                    reported_txt = "sí" if _is_reported(known, repo) else "no"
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
VIGILANTE_LOG = ".vigilante-turnos.log"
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


def _accion_previa(root: str, sid: str) -> str | None:
    """Última acción del vigilante sobre la sesión según el log (de aquí se
    deriva el conteo de cortes, sin archivo de estado aparte)."""
    try:
        with open(os.path.join(root, VIGILANTE_LOG), encoding="utf-8") as f:
            ultima = None
            for line in f:
                try:
                    e = json.loads(line)
                except ValueError:
                    continue
                if isinstance(e, dict) and e.get("sid") == sid and e.get("accion") in ("corte", "bloqueo"):
                    ultima = e["accion"]
            return ultima
    except FileNotFoundError:
        return None


def _registrar_vigilante(root: str, sid: str, sin_s: float, accion: str, detalle: str) -> None:
    """Una línea por corte: sesión, segundos sin tokens y resultado."""
    with open(os.path.join(root, VIGILANTE_LOG), "a", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.write(json.dumps({"sid": sid, "sin_tokens_s": round(sin_s),
                            "accion": accion, "detalle": detalle},
                           ensure_ascii=False) + "\n")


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
    lanzados = _load_log_sids(root)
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
        previa = _accion_previa(root, sid)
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
            _registrar_vigilante(root, sid, sin_s, "corte", detalle)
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
            _registrar_vigilante(root, sid, sin_s, "bloqueo", "segundo cuelgue, sin reintento")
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
    return pm_sessions.api(opencode(), "session.form", sid)


def _form_cancelar(sid: str, form_id: str, cancelar=None):
    """Cancela el form (DELETE /api/session/<sid>/form/<formID>)."""
    if cancelar is not None:
        return cancelar(sid, form_id)
    return pm_sessions.api(opencode(), "session.form.cancel", sid, {"formID": form_id})


def _normalizar_forms(respuesta) -> list:
    """La lista de forms venga como lista pelada o envuelta en un objeto."""
    if isinstance(respuesta, dict):
        for clave in ("forms", "data", "items"):
            valor = respuesta.get(clave)
            if isinstance(valor, list):
                return valor
        return []
    return respuesta if isinstance(respuesta, list) else []


def _form_id(form) -> str | None:
    if not isinstance(form, dict):
        return None
    for clave in ("id", "formID", "formId"):
        valor = form.get(clave)
        if isinstance(valor, str) and valor:
            return valor
    return None


def _form_kind(form) -> str | None:
    if not isinstance(form, dict):
        return None
    meta = form.get("metadata")
    if isinstance(meta, dict) and isinstance(meta.get("kind"), str):
        return meta["kind"]
    if isinstance(form.get("kind"), str):
        return form["kind"]
    return None


def _form_inicio_ms(form, alternativo=None):
    """Inicio del form en ms (tolera s o ms); sin reloj propio vale el
    inicio del tool en running que lo dejó colgado."""
    if isinstance(form, dict):
        for clave in ("time_created", "timeCreated", "created", "createdAt", "timestamp"):
            valor = form.get(clave)
            if isinstance(valor, bool) or not isinstance(valor, (int, float)) or valor <= 0:
                continue
            return int(valor) if valor > 1e11 else int(valor * umbrales.MS_POR_SEG)
    return alternativo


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
                forms = _normalizar_forms(_forms_abiertos(sid, listar))
            except Exception as e:
                candidatas.append((sid, parent, titulo, None, f"listar falló: {e}"))
                continue
            _, inicio_tool = _tool_en_running(db, sid)
            for form in forms:
                if _form_kind(form) != "question":
                    continue
                fid = _form_id(form)
                if fid is None:
                    continue
                inicio = _form_inicio_ms(form, inicio_tool)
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
            elif _is_dev(parent, titulo):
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
PTY_PATRON = "opencode-pty daemon"
PTY_TOPE_ZOMBIS = 800
PTY_TOPE_BLOQUEO = 1800
PTY_LOG = ".zombis-pty.log"
PTY_AVISO = ".zombis-pty-avisado"


def _pty_daemons(patron: str = PTY_PATRON, lineas=None,
                 yo: int | None = None) -> list[int]:
    """Pids cuyo comando contiene el patron. claude M-2 usa `pgrep -f`, pero
    verificado en runtime 2026-11-20: pgrep no ve al daemon desde un hijo
    suyo (excluye ancestros; el --reap tambien se corre a mano desde un
    shell pty), mientras `ps` lo ve desde cualquier contexto. Se excluye la
    propia cadena de ancestros (la proteccion que pgrep trae de fabrica):
    un shell que menciona al patron no es el daemon."""
    if lineas is None:
        r = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,command="],
                           capture_output=True, text=True)
        lineas = r.stdout.splitlines()
    if yo is None:
        yo = os.getpid()
    ppid_de: dict[int, int] = {}
    candidatos: list[int] = []
    for ln in lineas:
        partes = ln.split(None, 2)
        if len(partes) != 3:
            continue
        try:
            pid, ppid = int(partes[0]), int(partes[1])
        except ValueError:
            continue
        ppid_de[pid] = ppid
        if patron in partes[2]:
            candidatos.append(pid)
    ancestros = set()
    p = yo
    while p in ppid_de and p not in ancestros:
        ancestros.add(p)
        p = ppid_de[p]
    return [pid for pid in candidatos if pid not in ancestros]


def _pty_hijos(pid: int, lineas=None) -> tuple[int, int]:
    """(zombis, vivos) hijos directos del daemon: STAT con Z vs sin Z, con
    `ps -A -o ppid=,stat=` (metodo exacto de claude M-2). Los nietos no
    cuentan. «Trabajo vivo» = vivos > 0: cualquier comando pty en curso."""
    if lineas is None:
        r = subprocess.run(["ps", "-A", "-o", "ppid=,stat="],
                           capture_output=True, text=True)
        lineas = r.stdout.splitlines()
    zombis = vivos = 0
    for ln in lineas:
        partes = ln.split()
        if len(partes) != 2:
            continue
        try:
            ppid = int(partes[0])
        except ValueError:
            continue
        if ppid != pid:
            continue
        if "Z" in partes[1]:
            zombis += 1
        else:
            vivos += 1
    return zombis, vivos


def _pty_muerto(pid: int) -> bool:
    """El daemon ya no corre: desaparecio o quedo zombi (un zombi no ejecuta
    nada y sus hijos ya fueron readoptados). Solo lectura."""
    r = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)],
                       capture_output=True, text=True)
    estado = (r.stdout or "").strip()
    return not estado or "Z" in estado


def _pty_anotar(root: str, estado: str, pid: int, zombis: int, vivos: int) -> None:
    """Una linea en UTC por cambio de estado (claude M-1: sin el ruido de
    anotar cada chequeo)."""
    ts = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    with open(os.path.join(root, PTY_LOG), "a", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.write(f"{ts} {estado} pid={pid} zombis={zombis} vivos={vivos}\n")


def _pty_ultimo_estado(root: str, pid: int) -> str | None:
    """Ultimo estado anotado para este pid, o None si nunca supero el umbral."""
    try:
        with open(os.path.join(root, PTY_LOG), encoding="utf-8") as f:
            lineas = f.readlines()
    except FileNotFoundError:
        return None
    marca = f"pid={pid}"
    for ln in reversed(lineas):
        partes = ln.split()
        if len(partes) >= 2 and marca in partes[2:]:
            return partes[1]
    return None


def _pty_terminar(pid: int) -> bool:
    """SIGTERM y espera; SIGKILL si sigue vivo (claude usa solo TERM; el KILL
    es respaldo para garantizar que los zombis se recogen). True si el
    daemon ya no corre por accion nuestra. Solo toca el pid dado."""
    if _pty_muerto(pid):
        return False  # murio solo: no lo reiniciamos nosotros
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        return True
    except (PermissionError, OSError):
        return False
    fin = time.monotonic() + 5.0
    while time.monotonic() < fin:
        if _pty_muerto(pid):
            return True
        time.sleep(0.2)
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        return True
    except (PermissionError, OSError):
        return False
    fin = time.monotonic() + 5.0
    while time.monotonic() < fin:
        if _pty_muerto(pid):
            return True
        time.sleep(0.2)
    return False


def _pty_avisar_po(root: str, pid: int, texto: str, en_seco: bool) -> str:
    """Un solo [bloqueo] al PO por pid (marca con el pid: un daemon nuevo
    rearma el aviso). En seco solo lo anuncia."""
    marca = os.path.join(root, PTY_AVISO)
    try:
        with open(marca, encoding="utf-8") as f:
            avisado = f.read().strip()
    except FileNotFoundError:
        avisado = ""
    if avisado == str(pid):
        return ""
    if en_seco:
        return f"pty {pid}: bloquearia al PO ({texto})"
    inbox.send(root, "PO", "vigilante", f"[bloqueo] pty {pid}: {texto}. "
               "El daemon no se puede reiniciar solo: revisa la maquina.")
    with open(marca, "w", encoding="utf-8") as f:
        f.write(str(pid) + "\n")
    return f"pty {pid}: [bloqueo] al PO ({texto})"


def vigilar_pty(repo: str, en_seco: bool = False, descubrir=None, contar=None,
                dormir=None, espera_s: float = 5.0,
                tope_espera_s: float = 45.0,
                tope_zombis: int = PTY_TOPE_ZOMBIS,
                tope_bloqueo: int = PTY_TOPE_BLOQUEO) -> list[str]:
    """Reinicia el daemon opencode-pty solo sin trabajo vivo (regla claude
    M-1/M-2). Por cada daemon con >=800 zombis: sin hijos vivos lo termina
    (los zombis se recogen al morir el padre); con vivos espera la ventana
    (cada 5 s, acotado a tope_espera_s para no trabar el --reap) y si no
    llega no lo toca; a >=1800 con vivos, un [bloqueo] al PO. Solo anota
    cambios de estado en .zombis-pty.log (UTC). En seco no mata, no anota
    ni avisa."""
    root = gestion.inbox_root(repo)
    if descubrir is None:
        descubrir = _pty_daemons
    if contar is None:
        contar = _pty_hijos
    if dormir is None:
        dormir = time.sleep
    lines: list[str] = []
    for pid in descubrir():
        zombis, vivos = contar(pid)
        if zombis < tope_zombis:
            continue
        if vivos > 0:
            if not en_seco and tope_espera_s > 0:
                fin = time.monotonic() + tope_espera_s
                while vivos > 0 and time.monotonic() < fin:
                    dormir(espera_s)
                    zombis, vivos = contar(pid)
            if vivos > 0:
                if _pty_ultimo_estado(root, pid) != "espera":
                    if not en_seco:
                        _pty_anotar(root, "espera", pid, zombis, vivos)
                    lines.append(f"pty {pid}: {zombis} zombis pero {vivos} vivos,"
                                 " sin reinicio (espera)")
                if zombis >= tope_bloqueo:
                    aviso = _pty_avisar_po(
                        root, pid, f"{zombis} zombis con {vivos} vivos", en_seco)
                    if aviso:
                        lines.append(aviso)
                continue
        if en_seco:
            lines.append(f"pty {pid}: reiniciaria ({zombis} zombis, sin trabajo vivo)")
            continue
        if _pty_terminar(pid):
            _pty_anotar(root, "reinicio", pid, zombis, vivos)
            lines.append(f"pty {pid}: reiniciado ({zombis} zombis, sin trabajo vivo)")
        elif _pty_muerto(pid):
            _pty_anotar(root, "externo", pid, zombis, vivos)
            lines.append(f"pty {pid}: murio solo, nada que reiniciar")
        else:
            _pty_anotar(root, "fallo", pid, zombis, vivos)
            lines.append(f"pty {pid}: no murio con TERM/KILL")
            aviso = _pty_avisar_po(root, pid, "no muere con TERM/KILL", en_seco)
            if aviso:
                lines.append(aviso)
    return lines


def _lanzar_sids(root: str) -> set[str]:
    """Sesiones que lanzar.py registró en inbox/.lanzar/log."""
    try:
        return _load_log_sids(root) | {e.get("session") for e in inbox.launch_records(root)
                                                     if e.get("session")}
    except Exception:
        return set()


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
    lanzar = _lanzar_sids(root)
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
        if _is_dev(cparent, ctitle) or cid in lanzar:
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
    lanzar = _lanzar_sids(root)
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
                log(root, pm, f"borrado falló {sid} (dev terminado): {e}")
                lines.append(f"borrado falló {sid}: {e}")
                continue
            log(root, pm, f"borrada sesión {sid} (dev terminado)")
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
                log(root, pm, f"borrado falló {vieja} (PM reemplazado por {nueva}): {e}")
                lines.append(f"borrado falló {vieja}: {e}")
                continue
            log(root, pm, f"borrada sesión {vieja} (PM reemplazado por {nueva})")
            lines.append(f"borrada {vieja} (PM reemplazado por {nueva})")
    finally:
        if candado is not None:
            candado.close()
    return lines


def etiqueta_barrido(repo: str) -> str:
    """Etiqueta launchd del job de barrido de un proyecto (alcance 3).

    Igual forma que el job operativo (`cl.jitdata.<repo>.sweep`): el nombre
    del repo saneado, sin espacios que rompan `launchctl`.
    """
    nombre = re.sub(r"[^A-Za-z0-9_.-]", "-", os.path.basename(os.path.abspath(repo)))
    return f"cl.jitdata.{nombre}.sweep"


def texto_plist_barrido(repo: str, wake_py: str | None = None,
                        python: str | None = None, casa: str | None = None) -> str:
    """Texto del plist launchd que corre `wake.py --sweep <repo>` cada 300 s.

    Puro (sin escribir ni cargar nada): `instala_barrido` lo deja en
    ~/Library/LaunchAgents para que `relay init` lo deje instalado.
    `casa` es doble para los candados (por defecto, la casa actual).
    """
    repo = os.path.abspath(repo)
    nombre = os.path.basename(repo)
    wake_py = wake_py or os.path.abspath(__file__)
    python = python or sys.executable
    casa = casa or os.path.expanduser(str(Path.home()))
    etiqueta = etiqueta_barrido(repo)
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
\t<key>EnvironmentVariables</key>
\t<dict>
\t\t<key>PATH</key>
\t\t<string>{casa}/.opencode/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
\t</dict>
\t<key>Label</key>
\t<string>{etiqueta}</string>
\t<key>ProgramArguments</key>
\t<array>
\t\t<string>{python}</string>
\t\t<string>{wake_py}</string>
\t\t<string>--sweep</string>
\t\t<string>{repo}</string>
\t</array>
\t<key>RunAtLoad</key>
\t<true/>
\t<key>StandardErrorPath</key>
\t<string>{casa}/Library/Logs/{nombre}-sweep.log</string>
\t<key>StandardOutPath</key>
\t<string>{casa}/Library/Logs/{nombre}-sweep.log</string>
\t<key>StartInterval</key>
\t<integer>{BARRIDO_INTERVALO_S}</integer>
\t<key>WorkingDirectory</key>
\t<string>{repo}</string>
</dict>
</plist>
"""


def instala_barrido(repo: str, agentes: str | None = None,
                     ejecuta=None) -> str:
    """Deja el job de barrido del proyecto instalado (alcance 3: `relay init`).

    Escribe el plist y lo carga con launchd. `agentes` y `ejecuta` son dobles
    para los candados (por defecto, ~/Library/LaunchAgents y launchctl real).
    Devuelve la ruta del plist.
    """
    if ejecuta is None:
        def ejecuta(argv):
            subprocess.run(argv, check=True)
    if agentes is None:
        agentes = os.path.expanduser("~/Library/LaunchAgents")
    os.makedirs(agentes, exist_ok=True)
    destino = os.path.join(agentes, etiqueta_barrido(repo) + ".plist")
    with open(destino, "w", encoding="utf-8") as f:
        f.write(texto_plist_barrido(repo))
    try:
        # El job puede venir ya cargado: el load sobre un job cargado falla.
        # Descargar primero deja la instalación idempotente (instalar dos
        # veces no rompe); si no estaba cargado, la descarga falla y se sigue.
        ejecuta(["launchctl", "unload", "-w", destino])
    except Exception:
        pass
    ejecuta(["launchctl", "load", "-w", destino])
    return destino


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
    if paused and not paused["owner"] and _once(root, f"pausa-sin-dueno {_mtime(root, '.pausa')}"):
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
                if owner and idle_for >= pausa_alerta and _once(root, f"pausa-idle {sid} {idle_since(db, sid)}"):
                    inbox.send(root, "PO", "barrido",
                               f"[bloqueo] Pausa activa ({paused['ticket']}) y su dueño {pm} lleva "
                               f"{idle_for / umbrales.SEG_POR_MIN:.0f} min idle tras el empujón: nadie más puede "
                               f"trabajar. Revisa su sesión registrada {sid}.")
                    log(root, pm, f"pause owner idle {idle_for / umbrales.SEG_POR_MIN:.0f} min, PO told")
                    done.append(f"{pm} {sid}: pause owner idle, the PO was told")
                    continue
                done.append(f"{pm} {sid}: already nudged, waiting for news")
                continue
            text = PAUSE_NUDGE if owner else NUDGE
            if not dispatch(db, root, pm, sid,
                            text.format(pm=pm, minutes=round(idle_for / umbrales.SEG_POR_MIN), ticket=(paused or {}).get("ticket")),
                            send):
                continue
            log(root, pm, f"nudged {sid} after {idle_for / umbrales.SEG_POR_MIN:.0f} min idle")
            done.append(f"{pm} {sid}: nudged after {idle_for / umbrales.SEG_POR_MIN:.0f} min idle")
    finally:
        db.close()
    # GitHub no escribe al buzón por sí solo. El barrido de 5 min recupera el aviso
    # aunque el PM haya abierto el PR y olvidado enviarlo al PO.
    for notice in pr_watch.scan(repo):
        log(root, "prs", notice)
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


REAP_LOCK_NAME = "reap.lock"


def _git_common_dir(repo: str) -> str:
    """El dir git compartido por el repo y todos sus worktrees.

    Si git no lo resuelve, cae a repo/.git: el reap sigue igual.
    """
    try:
        r = subprocess.run(["git", "-C", repo, "rev-parse", "--git-common-dir"],
                           capture_output=True, text=True)
        d = (r.stdout or "").strip()
        if r.returncode == 0 and d:
            return d if os.path.isabs(d) else os.path.normpath(os.path.join(repo, d))
    except Exception:
        pass
    return os.path.join(repo, ".git")


def reap_lock_path(repo: str) -> str:
    """El candado anti-solape del repo: vive en git-common-dir, así dos worktrees
    del mismo repo resuelven al mismo archivo (realpath: /var es /private/var)."""
    return os.path.join(os.path.realpath(_git_common_dir(repo)), REAP_LOCK_NAME)


def _reap_try_lock(repo: str):
    """Toma el candado anti-solape sin bloquear. Retorna el archivo con el
    candado tomado, o None si otro --reap lo tiene (el que llega sale con 0).

    Si el archivo no se abre o el flock falla por otra causa, retorna un archivo
    sin candado real: el reap sigue (la disponibilidad manda sobre la exclusión).
    """
    path = reap_lock_path(repo)
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
    except OSError:
        pass
    try:
        fh = open(path, "w")
    except OSError:
        return open(os.devnull, "w")
    try:
        fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        fh.close()
        return None
    except OSError:
        pass  # flock no disponible: sigue sin exclusión antes que romper el reap
    return fh


def reap(repo: str, older: float = 24.0) -> list[str]:
    """Reap the stale worktrees and idle postgres of the app repo; log what it did in its mailbox."""
    root = gestion.inbox_root(repo)
    lines = stale_worktrees.reap(repo, "main", stale_worktrees.in_use(), older)
    lines += stale_worktrees.stop_postgres(stale_worktrees.PG_ROOT, older)
    for line in lines:
        if not line.startswith("kept"):
            log(root, "reap", line)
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
        log(root, pm, f"wake failed for {sid}: {exc}")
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
        anunciados=lambda sid: woken_ids(root, pm, sid),
        encontrar_sesion=lambda: encontrar_sesion(db, root, pm),
        ocupada=lambda sid: sesion_ocupada(db, sid),
        # M-629 (R4, fix 3): pasado el tope de reenvios sin ack el aviso es
        # el resumen, no el cuerpo (resumen_wake; None = entrega normal).
        construir_aviso=lambda ids: inbox.resumen_wake(root, pm) or TEXT.format(
            pm=pm, ids=", ".join(ids), script=script, root=root),
        entregar=lambda sid, texto: entregar_aviso(db, root, pm, sid, texto, send),
        registrar_decision=lambda what: log(root, pm, what),
        mensaje_sin_sesion=lambda: ("skipped: no opencode session registered for this mailbox"
                                    if pm_sessions.managed(pm) else
                                    "skipped: no opencode session has run `relay inbox read`"
                                    " on this mailbox"),
        observar_ronda=lambda msgs: _stale_bloqueos(root, pm, msgs),
        avisar_sin_sesion=lambda msgs: _notify_po_bloqueo(root, pm, msgs, "skipped sin sesión"),
        tras_entregar=tras,
        espera=wait, intervalo=poll, dormir=time.sleep, ahora=time.monotonic)


def _inside(path: str, top: str) -> bool:
    path = os.path.realpath(path)
    return path == top or path.startswith(top + os.sep)


def worktrees(repo: str) -> list[str]:
    """The repo's other worktrees: a dev launched in one still works for this repo."""
    out = subprocess.run(["git", "-C", repo, "worktree", "list", "--porcelain"],
                         capture_output=True, text=True).stdout
    return [os.path.realpath(line[9:]) for line in out.splitlines()
            if line.startswith("worktree ")][1:]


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
        places = [os.path.realpath(repo)] + worktrees(repo)
        ever = [d for (d,) in db.execute("select distinct directory from session_v2")]
        if not any(_inside(d or "", p) for d in ever for p in places):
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
                if any(_inside(d or "", p) for p in places)]
    finally:
        db.close()


def manage_pm(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="wake.py --pm")
    parser.add_argument("inbox")
    parser.add_argument("buzon", nargs="?")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--adoptar", metavar="ID")
    mode.add_argument("--repo", help="checkout principal para crear una sesión")
    parser.add_argument("--reemplazar", metavar="ID_ACTUAL")
    args = parser.parse_args(argv)
    root = mailbox_root(args.inbox)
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
            repo = os.path.realpath(repo_arg(args.repo))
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
        repo = repo_arg(argv[1])
        print("\n".join(cierre_auto.barrido(repo, en_seco=True)) or "nada que cerrar")
        return 0
    if len(argv) == 2 and argv[0] == "--instala-barrido":
        print(instala_barrido(repo_arg(argv[1])))
        return 0
    if len(argv) == 2 and argv[0] == "--sweep":
        repo = repo_arg(argv[1])
        root = mailbox_root(repo)
        try:
            # El check devuelve 1 cuando informa alertas. El barrido sigue en ambos casos.
            inbox.main(["check", root])
        except Exception as exc:
            print(f"inbox check: {exc}", file=sys.stderr)
        print("\n".join(sweep(repo)) or "nobody idle")
        print("paused: no reap" if inbox.pause(root) else "\n".join(reap(repo)))
        for line in archivar.archive(repo, tables=False):
            log(root, "archivo", line)
            print(line)
        return 0
    if len(argv) in (2, 3) and argv[0] == "--reap":
        repo = repo_arg(argv[1])
        en_seco = len(argv) == 3 and argv[2] == "--en-seco"
        if len(argv) == 3 and not en_seco:
            print("uso: wake.py --reap <repo> [--en-seco]", file=sys.stderr)
            return 2
        root = mailbox_root(repo)
        candado = _reap_try_lock(repo)
        if candado is None:
            msg = "otro reap en curso, se omite este reap"
            log(root, "reap", msg)
            print(msg)
            return 0
        try:
            t0 = time.monotonic()
            if not en_seco:
                for line in reap_finished(repo):
                    log(root, "aviso-dev", line)
                    print(line)
            for line in reap_borrados(repo, en_seco=en_seco):
                print(line)
            for line in vigilar_turnos(repo, en_seco=en_seco):
                if not en_seco:
                    log(root, "vigilante", line)
                print(line)
            for line in barrer_forms_colgados(repo, en_seco=en_seco):
                if not en_seco:
                    log(root, "form-colgado", line)
                print(line)
            for line in avisar_busy_largo(repo, en_seco=en_seco):
                if not en_seco:
                    log(root, "busy-largo", line)
                print(line)
            for line in vigilar_pty(repo, en_seco=en_seco):
                if not en_seco:
                    log(root, "pty", line)
                print(line)
            if en_seco:
                print(f"reap en seco: {time.monotonic() - t0:.1f} s")
        finally:
            candado.close()
        return 0
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    root, pm = mailbox_root(argv[0]), argv[1]
    inbox.path_of(root, pm)  # validates the name
    print(run(root, pm))
    return 0

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
