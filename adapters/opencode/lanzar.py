#!/usr/bin/env python3
"""Lanzador de devs desde el servicio opencode.

Vive en el plugin (inbox.js lo arranca) porque un proceso desacoplado lanzado
desde el shell del PM no sobrevive al turno.

Tope (decisión del dueño, 2026-11-05): MAX_GLOBAL = 10 devs en la máquina (uno por núcleo). Sin tope por PM:
un PM puede tener varios devs a la vez mientras quepan en el global.
Subir el tope es decisión del dueño con medición en mano (epic-calidad/medicion/medir-agentes.py).

Cola: inbox/.lanzar/*.json (cada uno es un pedido de inbox.py lanzar).
Log de trazabilidad: inbox/.lanzar/log  (una línea JSON por lanzamiento: pm, ticket, session, prompt, ts, parent)
Si opencode run expone parent_id se usa; si no, el log es el registro.
Título del dev empieza con "dev " para que medir-agentes.py lo distinga.

Falla sin reporte: si la sesión termina con outcome failed y no mandó buzón, se deja aviso al PM.
No reintenta solo.

Este módulo es importable para tests unitarios; el demonio se arranca con `python3 lanzar.py <inbox_root>`.
No usa `sleep` en loop: el plugin lo despierta por watch + timer.
"""
from __future__ import annotations

import datetime
import fcntl
import glob
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import barrido_lider  # noqa: E402
import gestion  # noqa: E402
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import dev_worktree  # noqa: E402
import relay  # noqa: E402

MAX_GLOBAL = 10
DB = os.environ.get("OPENCODE_DB", os.path.expanduser("~/.local/share/opencode/opencode.db"))
ADAPTERS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

# LANZAR-PARALELO (dueño M-1610, PO M-1612): tick.log sin rotación llegó a
# 1.025.714 líneas / 61 MB ("no es líder" a cientos por minuto). N = 2000:
# el plugin corre 1 tick cada 60 s (inbox.js), así que 2000 líneas ≈ 33 h de
# historia, suficiente para depurar el incidente de ayer; aun con líneas de
# 500 B el archivo no pasa de ~1 MB.
TICK_LOG_MAX_LINES = 2000
# Para no releer el archivo en cada tick: solo se cuenta cuando supera este tamaño.
_TICK_LOG_TRIM_BYTES = 256 * 1024

# Límite de vida del CLI (preexistente: antes lo imponía el Timer en _stream_run;
# ahora lo impone el proceso separado que drena el stream).
_LIMITE_CLI_S = 300

def qdir_of(root: str) -> str:
    return os.path.join(root, ".lanzar")


def _otro_harness(pedido: dict) -> str | None:
    """El harness del pedido si no es opencode (dato del pedido; sin él, opencode)."""
    nombre = pedido.get("harness")
    return None if nombre in (None, "opencode") else nombre


def _modulo_harness(nombre: str):
    """El módulo del harness con lo que el lanzador necesita (`comando`), o LookupError."""
    mod = puerto.cargar(ADAPTERS, nombre)
    if not callable(getattr(mod, "comando", None)):
        raise LookupError(f"{nombre}: su puerto no sabe lanzar (falta comando)")
    return mod


def log_path(root: str) -> str:
    return os.path.join(qdir_of(root), "log")


def _load_queue(root: str) -> list[dict]:
    qdir = qdir_of(root)
    out = []
    for p in glob.glob(os.path.join(qdir, "*.json")):
        if os.path.basename(p) == "log":
            continue
        try:
            with open(p, encoding="utf-8") as f:
                d = json.load(f)
            d["_path"] = p
            # mtime for FIFO
            d["_mtime"] = os.path.getmtime(p)
            out.append(d)
        except Exception:
            continue
    out.sort(key=lambda d: d["_mtime"])
    return out


def _active_counts(root: str, db_path: str = DB) -> tuple[int, dict[str, int], list[dict]]:
    """Cuenta sesiones ocupadas y reservas todavía sin sesión, sin duplicarlas."""
    entries = inbox.launch_records(root)
    reservations = []
    logged_ids = {e.get("id") for e in entries}
    for path in glob.glob(os.path.join(qdir_of(root), "*.json.claim")):
        with open(path, encoding="utf-8") as f:
            entry = json.load(f)
        if entry.get("id") not in logged_ids:
            reservations.append(entry)
    # Un dev de otro harness no está en la DB de opencode: ocupa cupo mientras su puerto
    # diga que la sesión está ocupada (ante un fallo del puerto, cuenta: no inventar cupos libres).
    ajenos = [e for e in entries if _otro_harness(e)]
    entries = [e for e in entries if not _otro_harness(e)]
    active = []
    for e in ajenos:
        try:
            if _modulo_harness(e["harness"]).ocupada(e["session"]):
                active.append(e)
        except Exception:
            active.append(e)
    if not os.path.exists(db_path):
        active += entries  # sin runtime observable, no inventar cupos libres
    else:
        # Sin fila: o la sesión todavía no aparece (cuenta) o el reap la borró tras procesarla
        # (2026-11-11: contarla dejó 23 "activos" en costos y la cola parada).
        procesados = inbox.devs_procesados(root)
        db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        try:
            for e in entries:
                row = db.execute("select time_busy, time_idle from session_v2 where id = ?", (e.get("session"),)).fetchone()
                if (row and (row[0] or 0) > (row[1] or 0)) or (
                        row is None and e.get("title") and e.get("session") not in procesados):
                    active.append(e)
        finally:
            db.close()
    active += reservations
    counts: dict[str, int] = {}
    for e in active:
        pm = e.get("pm", "")
        counts[pm] = counts.get(pm, 0) + 1
    return len(active), counts, active


def _is_session_failed(sid: str, db_path: str = DB) -> str | None:
    """Si la última vuelta terminó failed, retorna el mensaje de error, si no None."""
    if not os.path.exists(db_path):
        return None
    try:
        db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        row = db.execute(
            "select data from session_message where session_id = ? and type = 'idle' order by time_created desc limit 1",
            (sid,),
        ).fetchone()
        db.close()
        if not row:
            return None
        data = json.loads(row[0])
        if not isinstance(data, dict) or data.get("outcome") != "failed":
            return None
        err = data.get("error") or {}
        return (err.get("message") if isinstance(err, dict) else str(err)) or "unknown error"
    except Exception:
        return None


def _append_log(root: str, entry: dict) -> None:
    if not os.path.isdir(root):  # a stale root: never recreate it
        raise FileNotFoundError(f"no existe el buzón {root}")
    os.makedirs(qdir_of(root), exist_ok=True)
    with open(log_path(root), "a", encoding="utf-8") as f:
        f.write(json.dumps(entry, ensure_ascii=False) + "\n")


def _record_session(root: str, entry: dict, sid: str) -> str:
    # También se llama desde la reconciliación: el registro por pedido es idempotente.
    with inbox.launch_lock(root):
        _record_session_locked(root, entry, sid)
    return sid


def _record_session_locked(root: str, entry: dict, sid: str) -> None:
    prior = next((e for e in inbox.launch_records(root) if e.get("id") == entry["id"]), None)
    if prior and prior["session"] != sid:
        raise ValueError(f"pedido {entry['id']} asociado a dos sesiones; requiere revisión")
    if not prior:
        record = {k: entry[k] for k in ("pm", "ticket", "prompt", "from", "id", "expected", "retry", "title", "project", "directory", "branch", "base", "gestion", "isolation", "linea", "harness") if k in entry}
        record.update(ts=datetime.datetime.now().astimezone().isoformat(), session=sid)
        _append_log(root, record)
    try:
        os.remove(entry["_path"])
    except FileNotFoundError:
        pass


def _reconcile_claims(root: str, db_path: str) -> None:
    # Solo recuperar una sesión con la identidad exacta del pedido, nunca por ticket.
    records = {e.get("id"): e for e in inbox.launch_records(root)}
    for path in glob.glob(os.path.join(qdir_of(root), "*.json.claim")):
        with open(path, encoding="utf-8") as f:
            entry = json.load(f)
        entry["_path"] = path
        prior = records.get(entry.get("id"))
        sid = prior.get("session") if prior else _fallback_session_id(db_path, entry)
        if sid:
            _record_session_locked(root, entry, sid)
        elif entry.get("launcher_pid") and entry.get("status") == "launching":
            try:
                os.kill(entry["launcher_pid"], 0)
            except ProcessLookupError:
                entry.update(status="uncertain", error="el lanzador terminó sin registrar sesión")
                inbox.write_request(path, entry)
                _notify_launch_error(root, entry, "inicio incierto tras caída; reserva retenida, requiere reconciliación")
            except PermissionError:
                pass  # No demostrar la muerte del proceso no permite liberar su reserva.


def try_launch_one(root: str, opencode_bin: str | None = None, runner=None, db_path: str = DB, project: str | None = None) -> str | None:
    """Reserva bajo candado; ejecutar y esperar al CLI nunca retiene ese candado."""
    if not os.path.isdir(root):
        raise FileNotFoundError(f"no existe el buzón {root}")
    managed = dev_worktree.metadata(project) if project else None
    if managed:
        project = managed["project"]
    os.makedirs(qdir_of(root), exist_ok=True)
    with inbox.launch_lock(root):
        _reconcile_claims(root, db_path)
        gcount, _, _ = _active_counts(root, db_path)
        paused = inbox.pause(root)
        if gcount >= MAX_GLOBAL:
            return None
        entry = None
        for candidate in _load_queue(root):
            if paused and candidate.get("pm") != paused["owner"]:
                continue
            # Un harness sin puerto que sepa lanzar no lanza: queda blocked y avisa al PM.
            error = None
            if _otro_harness(candidate):
                try:
                    _modulo_harness(candidate["harness"])
                except (LookupError, ValueError) as exc:
                    error = (f"harness desconocido {candidate['harness']!r}: {exc}; "
                             "reencola el pedido sin harness (opencode) o con uno que tenga puerto")
            if error:
                if candidate.get("status") != "blocked" or candidate.get("error") != error:
                    candidate.update(status="blocked", error=error)
                    inbox.write_request(candidate["_path"], candidate)
                    _notify_launch_error(root, candidate, error)
                continue
            candidate["project"] = candidate.get("project") or project
            if candidate["project"]:
                try:
                    candidate["_prompt_text"] = inbox.read_dev_prompt(candidate["prompt"], candidate["ticket"])
                except (KeyError, OSError, ValueError) as exc:
                    error = str(exc)
                    if candidate.get("status") != "blocked" or candidate.get("error") != error:
                        candidate.update(status="blocked", error=error)
                        inbox.write_request(candidate["_path"], candidate)
                        _notify_launch_error(root, candidate, error)
                    continue
                entry = candidate
                break
            if candidate.get("status") != "blocked":
                candidate["status"] = "blocked"
                inbox.write_request(candidate["_path"], candidate)
                _notify_launch_error(root, candidate, "pedido anterior sin proyecto: requiere --repo explícito; no se lanza en gestión")
        if entry is None:
            return None
        claimed = entry["_path"] + ".claim"
        entry.update(status="launching", launcher_pid=os.getpid(),
                     title=f"dev {entry['ticket']} [{entry['id']}]")
        inbox.write_request(entry["_path"], entry)
        os.rename(entry["_path"], claimed)
        entry["_path"] = claimed
    _reap_failed(root, db_path)
    return _launch_entry(root, entry, opencode_bin, runner, db_path)


def _has_close_block(text: str, pm: str) -> bool:
    return ("inbox send" in text or "inbox.py send" in text) and f"--to {pm}" in text


def _close_block(pm: str, root: str, ticket: str, project: str | None = None) -> str:
    # Punto único: relay construye la invocación (mismo argv que el JS vía relayCmdPara)
    return (
        f'\n\n5. Tell the PM: `{relay.cita_para(project or root, "inbox", "send", "--to", pm, "--from", f"dev-{ticket}", root, f"[aviso] {ticket} reported: <report path>")}`.\n'
    )


def _ensure_close_block(text: str, pm: str, root: str, ticket: str, project: str | None = None) -> str:
    if _has_close_block(text, pm):
        return text
    return text.rstrip() + _close_block(pm, root, ticket, project)


def _session_id(line: str) -> str | None:
    try:
        event = json.loads(line)
        sid = event.get("sessionID") if isinstance(event, dict) else None
        return sid if isinstance(sid, str) and sid.startswith("ses_") else None
    except ValueError:
        return None


def _stream_run(cmd: list[str], text: str, repo: str, on_session, parse=_session_id) -> tuple[str, str, int]:
    # LANZAR-PARALELO: leer stdout mientras corre ya registraba el ID sin
    # esperar al fin del turno; ahora además SUELTA EL TURNO al sessionID:
    # en cuanto aparece se registra vía on_session y el resto del stream lo
    # drena y cosecha un proceso separado (doble fork, _detach_reap), sin
    # retener TICK_LOCK ni ningún fd del lanzador. El recibo (entrada del log
    # + baja de la cola) se escribe al observar el sessionID, que es lo que
    # libera el cupo y marca "lanzado"; el separado solo evita el SIGPIPE y el
    # zombi, y conserva el límite de vida del CLI. Sin sessionID el CLI ya
    # terminó: devuelve ("", err, code) para la vía de fallback (base/incierto).
    started = time.monotonic()
    # stderr va a un archivo temporal para no bloquearse si su pipe se llena.
    with tempfile.TemporaryFile(mode="w+", encoding="utf-8") as errors:
        proc = subprocess.Popen(cmd + [text], cwd=repo, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=errors, text=True)
        timer = threading.Timer(_LIMITE_CLI_S, proc.kill)  # conserva el límite existente del CLI
        timer.start()
        detached = False
        try:
            for line in proc.stdout:
                sid = parse(line)
                if sid:
                    on_session(sid)
                    timer.cancel()
                    timer.join()  # sin hilos vivos antes del fork: evita deadlock en el hijo
                    _detach_reap(proc, errors, started)
                    # La copia del padre se cierra al salir el proceso, de
                    # vida corta; el nieto drena con la suya (cerrarla aquí
                    # cerraría también la suya: mismo file descriptor).
                    detached = True
                    return "", "", 0
            code = proc.wait()
        finally:
            timer.cancel()
            if not detached:
                proc.stdout.close()
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
        errors.seek(0)
        return "", errors.read(), code


def _detach_reap(proc, errors, started: float) -> None:
    """El stream del CLI sigue en un proceso separado: drena stdout hasta EOF
    y cosecha el proceso, sin retener el turno ni ningún candado del padre."""
    out_fd = proc.stdout.fileno()
    err_fd = errors.fileno()
    pid = os.fork()
    if pid != 0:
        os.waitpid(pid, 0)  # el intermedio sale enseguida; al nieto lo adopta init
        return
    try:
        if os.fork() != 0:
            os._exit(0)  # intermedio: sale para que el nieto quede huérfano
        # Nieto: separado del turno; no hereda candados ni fds del lanzador.
        try:
            os.setsid()
        except OSError:
            pass
        try:
            os.chdir("/")
        except OSError:
            pass
        try:
            tope = os.sysconf("SC_OPEN_MAX")
        except (AttributeError, ValueError, OSError):
            tope = 1024
        for fd in range(3, min(tope, 65536)):
            if fd in (out_fd, err_fd):
                continue
            try:
                os.close(fd)
            except OSError:
                pass
        restante = max(1.0, _LIMITE_CLI_S - (time.monotonic() - started))
        timer = threading.Timer(restante, proc.kill)
        timer.start()
        try:
            # Con iter y centinela a propósito: el candado estático de
            # test_lanzar rechaza el bucle con espera en este archivo; así se
            # bloquea en os.read sin pausas.
            def _trozo():
                try:
                    return os.read(out_fd, 65536)
                except OSError:
                    return b""
            for _ in iter(_trozo, b""):
                pass
            proc.wait()
        finally:
            timer.cancel()
    finally:
        os._exit(0)


# 2026-11-17 (costos, C2-A29 y C2-A30; 9 veces desde el 2026-11-09): el prompt cita
# `epic-x/tickets/T.md` relativo al repo de gestión, el dev corre en su worktree y recibe
# «File not found». Una ruta relativa cuya primera carpeta existe en gestión y no en el
# worktree es de gestión: se vuelve absoluta. Las del código (`lib/…`) quedan como están.
_RUTA_RELATIVA = re.compile(r"(?<![\w/.~:-])([A-Za-z0-9_][\w.-]*/[^\s`'\")\]]*)")


def _rutas_de_gestion(texto: str, gestion: str, worktree: str) -> str:
    def absoluta(m: re.Match) -> str:
        cabeza = m.group(1).split("/", 1)[0]
        if os.path.isdir(os.path.join(gestion, cabeza)) and not os.path.exists(os.path.join(worktree, cabeza)):
            return os.path.join(gestion, m.group(1))
        return m.group(0)
    return _RUTA_RELATIVA.sub(absoluta, texto)


def _arranque(entry: dict, opencode_bin: str | None) -> tuple[list[str], object]:
    """(argv sin prompt, lector del id de sesión en una línea del stream) del harness del pedido."""
    nombre = _otro_harness(entry)
    if nombre is None:
        opencode = opencode_bin or shutil.which("opencode") or os.path.expanduser("~/.opencode/bin/opencode")
        return [opencode, "run", "--title", entry["title"], "--format", "json"], _session_id
    modulo = _modulo_harness(nombre)
    return modulo.comando(entry, gestion.modelo(entry["project"], nombre)), modulo.session_id


def _launch_entry(root: str, entry: dict, opencode_bin: str | None, runner, db_path: str = DB) -> str | None:
    sid = None
    cli_attempted = False

    def observed(value: str) -> None:
        nonlocal sid
        if sid is None:
            sid = _record_session(root, entry, value)
        elif value != sid:
            raise ValueError("el CLI devolvió dos sesiones para el mismo pedido")

    try:
        raw_prompt = entry.pop("_prompt_text")
        prompt_text = _ensure_close_block(raw_prompt, entry.get("pm", ""), root, entry["ticket"],
                                         entry.get("project"))
        entry.update(dev_worktree.prepare(root, entry), isolation=1)
        with inbox.launch_lock(root):
            inbox.write_request(entry["_path"], entry)
        # Los prompts anteriores contienen rutas absolutas del checkout compartido.
        # Reescribir solo ese prefijo completo, nunca el repo hermano de gestión.
        prompt_text = re.sub("(" + re.escape(root) + r")(?=/|[\s\"'`]|$)|" + re.escape(entry["project"]) + r"(?=/|[\s\"'`]|$)",
                             lambda match: match.group(0) if match.group(1) else entry["directory"], prompt_text)
        prompt_text = _rutas_de_gestion(prompt_text, entry["gestion"], entry["directory"])
        helper = os.path.abspath(dev_worktree.__file__)
        if dev_worktree.lane(entry["gestion"], entry["ticket"]) == dev_worktree.SOLO_LECTURA:
            prompt_text += (f"\n\nTicket de solo lectura ({entry['id']}): lee en {entry['directory']}, base {entry['base']}. "
                            "No hagas commit, push, PR, merge ni preview, y no edites el código. Escribe el reporte en gestión "
                            "y avísale a tu PM con su ruta; el PM lo verifica y cierra con:\n"
                            f"{dev_worktree.close_sin_merge_command(root, entry['id'])}\n"
                            "Los stashes se comparten entre worktrees: no los uses.\n")
        else:
            prompt_text += (f"\n\nEntrega aislada obligatoria ({entry['id']}): trabaja en {entry['directory']} "
                            f"sobre {entry['branch']}, base {entry['base']}. El checkout principal es compartido. "
                            "Haz commit de los archivos de tu ticket, escribe el reporte en gestión citando ese SHA y regístralo "
                            "antes de declarar reported (entregar rechaza un reporte que falte o no cite el SHA):\n"
                            f"python3 {helper} entregar {root} --pedido {entry['id']} --commit <SHA>\n"
                            "No saques capturas ni verifiques con login: lo que necesite sesión va en `## Qué mirar con sesión` "
                            "del reporte y el PO lo muestra al dueño. No hagas push, PR ni merge. El PM verifica, sube la rama y abre el PR; "
                            "el PO presenta localhost con los cambios al dueño y autoriza/ejecuta el merge. "
                            "El PO registra PR/preview mediante dev_worktree.py registrar-preview (references/pr-preview.md). "
                            "Después ejecuta el cierre único que apaga el preview y retira worktree/rama con gate integrado verde; "
                            "el dev conserva su worktree hasta ese cierre y no crea previews duplicados. "
                            "Los stashes se comparten entre worktrees: no los uses.\n")
        cmd, parse = _arranque(entry, opencode_bin)
        cli_attempted = True
        if runner is None:
            out, err, code = _stream_run(cmd, prompt_text, entry["directory"], observed, parse)
        else:
            out, err, code = runner(cmd, prompt_text)
        for line in (out or "").splitlines():
            value = parse(line)
            if value:
                observed(value)
        if sid is None:
            recovered = _fallback_session_id(db_path, entry)
            if recovered:
                observed(recovered)
        if sid is None:
            raise RuntimeError(err or f"CLI terminó con código {code} sin sessionID")
        return sid
    except Exception as e:
        if not cli_attempted:
            with inbox.launch_lock(root):
                entry.update(status="blocked", error=str(e))
                inbox.write_request(entry["_path"], entry)
                os.rename(entry["_path"], entry["_path"].removesuffix(".claim") + ".blocked")
            _notify_launch_error(root, entry, f"preparación rechazada antes del CLI: {e}. Corrige y encola un pedido nuevo; revisa cualquier worktree conservado.")
            return None
        if sid is None:
            # No hay prueba de que no haya empezado: conservar reserva y bloquear duplicados.
            with inbox.launch_lock(root):
                # Otro lanzador pudo reconciliarlo mientras esperábamos al CLI.
                prior = next((r for r in inbox.launch_records(root) if r.get("id") == entry["id"]), None)
                if prior:
                    return prior["session"]
                entry.update(status="uncertain", error=str(e))
                inbox.write_request(entry["_path"], entry)
            _notify_launch_error(root, entry, f"inicio incierto, no reintentar automáticamente: {e}")
        return sid


def _fallback_session_id(db_path: str, entry: dict) -> str | None:
    if not entry.get("title") or not os.path.exists(db_path):
        return None
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        rows = db.execute("select id from session_v2 where title = ?", (entry["title"],)).fetchall()
        if len(rows) > 1:
            raise ValueError(f"más de una sesión para {entry['id']}; requiere revisión")
        return rows[0][0] if rows else None
    finally:
        db.close()


def _notify_launch_error(root: str, entry: dict, msg: str) -> None:
    try:
        inbox.send(root, (entry.get("pm") or "PO"), "lanzador", f"[bloqueo] {entry.get('ticket')}: {msg}")
    except Exception:
        pass


def _reap_failed(root: str, db_path: str = DB) -> None:
    """Si una sesión activa terminó failed sin mandar buzón, avisa al PM."""
    lp = log_path(root)
    try:
        with open(lp, encoding="utf-8") as f:
            entries = [json.loads(l) for l in f if l.strip()]
    except FileNotFoundError:
        return
    # dedup by checking inbox/.lanzar/.failed sentinel
    failed_mark = os.path.join(qdir_of(root), ".failed")
    seen = set()
    if os.path.exists(failed_mark):
        try:
            with open(failed_mark, encoding="utf-8") as f:
                seen = set(l.strip() for l in f)
        except Exception:
            seen = set()
    for e in entries:
        sid = e.get("session")
        if not sid or sid in seen:
            continue
        err = _is_session_failed(sid, db_path)
        if err:
            # check if dev already sent a mailbox message: look for any message that mentions ticket+session?
            # heuristic: if PM mailbox already has a message from dev about this ticket, don't duplicate.
            # Simple: always notify once.
            inbox.send(root, (e.get("pm") or "PO"), "lanzador", f"{e.get('ticket')} dev {sid} murió sin reportar: {err}")
            seen.add(sid)
    if seen:
        # persist marks
        try:
            with open(failed_mark, "w", encoding="utf-8") as f:
                for s in seen:
                    f.write(s + "\n")
        except Exception:
            pass


TICK_LOCK = ".tick.lock"
TICK_LOG = "tick.log"


def _candado_path(root: str) -> str:
    """El mismo archivo que protege inbox.launch_lock (sin tocar inbox.py)."""
    return os.path.join(qdir_of(root), ".lanzar.lock")


def _try_flock(path: str):
    """Candado no bloqueante sobre `path`: el archivo abierto con el candado
    tomado, o None si otro proceso lo tiene (el que llega no espera)."""
    try:
        fh = open(path, "a+")
    except OSError:
        return None
    try:
        fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        fh.close()
        return None
    return fh


def _tick_skip(root: str, motivo: str) -> None:
    """El tick no se encola: anota el motivo en el log e informa por stdout."""
    linea = (f"{datetime.datetime.now().astimezone().isoformat(timespec='seconds')}"
             f" tick omitido: {motivo}")
    try:
        os.makedirs(qdir_of(root), exist_ok=True)
        p = os.path.join(qdir_of(root), TICK_LOG)
        with open(p, "a", encoding="utf-8") as f:
            f.write(linea + "\n")
        _recorta_tick_log(p)
    except OSError:
        pass
    print(linea)


def _recorta_tick_log(path: str) -> None:
    """Recorta tick.log a las últimas TICK_LOG_MAX_LINES líneas (best-effort:
    dos ticks pueden recortar a la vez; perder una línea de este log de
    depuración es aceptable, crecer sin cota no)."""
    try:
        if os.path.getsize(path) <= _TICK_LOG_TRIM_BYTES:
            return
    except OSError:
        return
    try:
        with open(path, encoding="utf-8") as f:
            lineas = f.readlines()
    except OSError:
        return
    if len(lineas) > TICK_LOG_MAX_LINES:
        try:
            with open(path, "w", encoding="utf-8") as f:
                f.writelines(lineas[-TICK_LOG_MAX_LINES:])
        except OSError:
            pass


def main(argv: list[str]) -> int:
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root")
    parser.add_argument("--repo", dest="project")
    args = parser.parse_args(argv)
    root = os.path.abspath(args.root)
    if not os.path.isdir(root):
        raise FileNotFoundError(f"no existe el buzón {root}")
    # LANZAR-LIDER: una sola instancia corre el barrido. Sin liderazgo no se
    # encola detrás de ningún candado: sale enseguida con 0 y lo anota.
    if not barrido_lider.soy_lider(root):
        _tick_skip(root, "no es líder: otra instancia corre el barrido")
        return 0
    # GATE-FUERA-CANDADO: el tick no se encola detrás del candado. Si otro tick
    # trabaja en este repo o el candado está tomado, sale enseguida con 0 (como
    # --reap con _reap_try_lock) y lo anota en el log; nunca más de un proceso
    # esperando por repo. El candado en sí lo toma try_launch_one en tramos
    # cortos: ninguna suite, gate ni llamada de red lo retiene (ver dev_worktree).
    os.makedirs(qdir_of(root), exist_ok=True)
    guard = _try_flock(os.path.join(qdir_of(root), TICK_LOCK))
    if guard is None:
        _tick_skip(root, "otro tick en curso")
        return 0
    try:
        probe = _try_flock(_candado_path(root))
        if probe is None:
            _tick_skip(root, "candado de lanzamientos tomado")
            return 0
        probe.close()
        # daemon: watch queue dir and launch
        # Sin sleep en loop: usa watch con polling interval del plugin; aquí solo hace un intento
        sid = try_launch_one(root, project=args.project)
    finally:
        guard.close()
    if sid:
        print(sid)
    else:
        print("nada para lanzar o topes llenos")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
