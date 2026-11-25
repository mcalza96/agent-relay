#!/usr/bin/env python3
"""Política común del lanzador: cola, tick, cupo, recibo y CLI con sesión propia.

Vive en el núcleo (`scripts/`), no en un adapter. El plugin arranca
`adapters/opencode/lanzar.py`, que solo aporta lo propio de ese harness (sus
lecturas de DB/claims y su nombre) y delega aquí; no hay política en el adapter.

El cupo NO abre la base de ningún harness: le pregunta a cada adapter, por su
puerto, qué pedidos siguen vivos (`activas()`). Ante un error del puerto,
cuenta el pedido: no se inventan cupos libres. Tampoco resolvemos aquí la ruta
de esa base: `db_path` es una opción opaca que el adapter de opencode acepta o
resuelve por su cuenta.
"""
from __future__ import annotations

import datetime
import fcntl
import glob
import inspect
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import barrido_lider  # noqa: E402
import carga  # noqa: E402
import gestion  # noqa: E402
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import dev_worktree  # noqa: E402
import pm_sessions  # noqa: E402
import relay  # noqa: E402
import roles  # noqa: E402
import wake_nucleo  # noqa: E402

# El núcleo se registra a sí mismo bajo el nombre canónico que `wake_nucleo`
# usa para pedir el puerto. Así, cargue este archivo como `lanzar`, como
# `lanzar_nucleo` (adapter de opencode) o con cualquier otro nombre,
# `from lanzar import _puerto` ve SIEMPRE esta copia configurada: no puede
# aparecer una segunda copia de scripts/lanzar.py sin configurar
# (TICK-MODULO-UNICO). Ningún adapter necesita inyectar `sys.modules`.
sys.modules["lanzar"] = sys.modules[__name__]

MAX_GLOBAL = wake_nucleo.MAX_GLOBAL  # un solo tope, definido en el nucleo
# Harness por defecto para los pedidos sin campo `harness` (históricos y
# reencolados viejos): una sola fuente, el mismo valor en todo proceso
# (núcleo, `check`, `lanzables`, lanzador, tests), sin depender del orden de
# importación. Es "opencode" porque el servicio productivo despacha por el
# plugin de opencode (`adapters/opencode/lanzar.py`): con este valor el cupo
# que calcula `check` coincide con el que ve el lanzador (CUPO-REAL: el
# `None` anterior dejaba `desconocido` y un cupo fantasma de 10/10).
# Decisión del dueño (el ticket): sin clave de configuración nueva; el
# adapter ya no lo inyecta. Excepción al candado HARNESS-PUERTO, ver
# `scripts/harness-menciones.txt`.
PROPIO = "opencode"
ADAPTERS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "adapters"))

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


def log_path(root: str) -> str:
    return os.path.join(qdir_of(root), "log")


def _puerto(pedido: dict, root: str, **opciones):
    """Adapter del harness del pedido, o LookupError si no sabe lanzar.

    `opciones` (p. ej. la DB de prueba) se pasa solo al `crear` que la acepta:
    el núcleo no conoce la firma de cada adapter.
    """
    nombre = pedido.get("harness") or PROPIO
    mod = puerto.cargar(ADAPTERS, nombre)
    if puerto.LANZAR not in mod.CAPACIDADES:
        raise LookupError(f"{nombre}: su puerto no declara la capacidad lanzar")
    try:
        firmantes = inspect.signature(mod.crear).parameters
        admite_extra = any(p.kind == inspect.Parameter.VAR_KEYWORD
                           for p in firmantes.values())
        kw = {k: v for k, v in opciones.items() if k in firmantes or admite_extra}
    except (TypeError, ValueError):
        kw = {}
    return mod.crear(root, **kw)


def _rechazo_sin_guard(nombre: str) -> str | None:
    """Error visible si el harness no puede lanzar devs con guard, o None si puede.

    LANZAR-SIN-GUARD (dueño 2026-11-24, candado mínimo separado del ticket del
    guard): un harness sin GUARD declarado deja al dev sin guard. opencode
    (PROPIO) no cambia: sus devs corren bajo el plugin con guard.js. Sin
    variable ni opción para saltarlo.
    """
    if (nombre or PROPIO) == PROPIO:
        return None
    estado = puerto.cargar(ADAPTERS, nombre).MATRIZ.get(puerto.GUARD, {})
    if estado.get("estado") == "verificado":
        return None
    ticket = estado.get("ticket") or estado.get("motivo") or "el ticket pendiente de GUARD de este adapter"
    return (f"{nombre}: su puerto no declara la capacidad guard "
            f"(la cubre {ticket}); no se lanza sin guard")


def _rechazo_entrega_en_cola(root: str, candidate: dict, gestion: str | None = None) -> str | None:
    """ENTREGA-EN-COLA-VIVA: no relanzar un ticket con entrega en la cola del gate.

    El recibo lo escribe el gate al terminar; mientras la fila siga
    `encolado`/`corriendo` el pedido esta vivo para el cupo. Nombrar el `G-…`
    evita que el PM relance a ciegas mientras el gate espera su turno.
    """
    ticket = candidate.get("ticket")
    if not ticket:
        return None
    import gate_cola  # perezoso: la cola no se abre fuera del tick
    gestion = gestion or inbox._gestion_de(root) or os.path.dirname(os.path.abspath(root))
    viva = next((p for p in gate_cola._leer(gestion)
                 if p.get("tipo") == "entrega" and p.get("ticket") == ticket
                 and p.get("estado") in gate_cola.VIVOS), None)
    if viva is None:
        return None
    return (f"en cola, no reintentes: {ticket} tiene la entrega {viva['id']} "
            f"esperando en la cola del gate ({viva.get('estado')}); "
            "espera a que termine antes de relanzar")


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


def _active_counts(root: str, db_path: str | None = None) -> tuple[int, dict[str, int], list[dict]]:
    """Cupo: sesiones vivas según el puerto de cada harness + reservas sin sesión."""
    entries = inbox.launch_records(root)
    reservations = []
    logged_ids = {e.get("id") for e in entries}
    for path in glob.glob(os.path.join(qdir_of(root), "*.json.claim")):
        with open(path, encoding="utf-8") as f:
            entry = json.load(f)
        if entry.get("id") not in logged_ids:
            reservations.append(entry)
    active = [e for e in entries
              if wake_nucleo.vivo_para(wake_nucleo.estado_pedido(e, root, db_path), cupo=True)]
    active += reservations
    counts: dict[str, int] = {}
    for e in active:
        pm = e.get("pm", "")
        counts[pm] = counts.get(pm, 0) + 1
    return len(active), counts, active


def _append_log(root: str, entry: dict) -> None:
    if not os.path.isdir(root):  # a stale root: never recreate it
        raise FileNotFoundError(f"no existe el buzón {root}")
    os.makedirs(qdir_of(root), exist_ok=True)
    with open(log_path(root), "a", encoding="utf-8") as f:
        f.write(json.dumps(entry, ensure_ascii=False) + "\n")


# LINEA-CIERRE-LIMPIO punto 4: commits de línea que nombran ticket.
_INTEGRA_RE = re.compile(r"^(?:Reintegra|Integra|Revierte integra) ([A-Za-z0-9][A-Za-z0-9._-]*)\b")


def _ticket_de_subject(subject: str) -> str | None:
    """Ticket del commit de línea (`Integra T (pedido)`); None si no trae."""
    m = _INTEGRA_RE.match(subject)
    return m.group(1) if m else None


def _main_linea(project: str) -> str:
    """Main contra el que se mide «fuera de main»: el remoto si existe, si no el local."""
    for ref in ("refs/remotes/origin/main", "refs/heads/main"):
        done = subprocess.run(["git", "-C", project, "rev-parse", "--verify", ref],
                              capture_output=True, text=True)
        if done.returncode == 0:
            return done.stdout.strip()
    raise ValueError("sin main local ni remoto: no se puede verificar la línea")


def exigir_linea_para_lanzar(root: str, name: str) -> dict:
    """Antes de crear un pedido en una línea open, su rama no debe traer
    commits de tickets `dropped` o `closed` fuera de main: es código que el
    dueño ya descartó y la próxima PR se lo llevaría (LINEA-CIERRE-LIMPIO
    punto 4). Si los trae, rechaza con el comando para descartar la línea.
    Devuelve el registro de la línea.
    """
    import cierre_auto  # noqa: E402
    import status  # noqa: E402
    ln = dev_worktree.line(root, name)
    project, branch = ln["project"], ln["branch"]
    presente = subprocess.run(["git", "-C", project, "rev-parse", "--verify", f"refs/heads/{branch}"],
                              capture_output=True, text=True)
    if presente.returncode:
        raise ValueError(
            f"la línea {name} está abierta pero su rama {branch} no existe: "
            f"complétala con `dev_worktree.py linea descartar {root} --linea {name} --motivo \"<motivo>\"`")
    main = _main_linea(project)
    log = subprocess.run(["git", "-C", project, "log", "--first-parent", "--format=%H %s", f"{main}..{branch}"],
                         capture_output=True, text=True)
    if log.returncode:
        raise ValueError(f"no se pudo leer {branch} sobre main: {log.stderr.strip()}")
    sucios = []
    for row in log.stdout.splitlines():
        _sha, _, subject = row.partition(" ")
        if subject.startswith("Sincroniza "):
            continue
        ticket = _ticket_de_subject(subject)
        if ticket is None:
            continue
        try:
            filas = cierre_auto._filas(ln.get("gestion") or "", ticket)
        except (OSError, ValueError):
            continue
        if len(filas) == 1 and status.estado_de(filas[0][2][3]) in ("dropped", "closed"):
            sucios.append((ticket, subject))
    if sucios:
        detalle = ", ".join(f"{ticket} («{subject}»)" for ticket, subject in sucios)
        raise ValueError(
            f"la línea {name} arrastra commits de tickets {detalle} fuera de main "
            "(están dropped o closed): no se lanza en ella. Descártala con "
            f"`dev_worktree.py linea descartar {root} --linea {name} --motivo \"<motivo>\"`, "
            "vuelve a abrirla y repite el lanzamiento")
    return ln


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
        record = {k: entry[k] for k in ("pm", "ticket", "prompt", "from", "id", "expected", "retry", "title", "project", "directory", "branch", "base", "gestion", "isolation", "linea", "harness", "auto") if k in entry}
        record.update(ts=datetime.datetime.now().astimezone().isoformat(), session=sid)
        _append_log(root, record)
    try:
        os.remove(entry["_path"])
    except FileNotFoundError:
        pass


def try_launch_one(root: str, opencode_bin: str | None = None, runner=None, db_path: str | None = None, project: str | None = None, cuota_vista=None) -> str | None:
    """Reserva bajo candado; ejecutar y esperar al CLI nunca retiene ese candado."""
    if not os.path.isdir(root):
        raise FileNotFoundError(f"no existe el buzón {root}")
    managed = dev_worktree.metadata(project) if project else None
    if managed:
        project = managed["project"]
    os.makedirs(qdir_of(root), exist_ok=True)
    # Toda marca vencida se reanuda antes de mirar la cola, fuera del candado
    # de lanzamiento (reanudar_cuota toma su propio flock).
    for path in glob.glob(os.path.join(root, wake_nucleo.CUOTA_PREFIJO + "*")):
        nombre = os.path.basename(path)[len(wake_nucleo.CUOTA_PREFIJO):]
        wake_nucleo.reanudar_cuota(root, nombre)
    cuota_vista = cuota_vista if cuota_vista is not None else set()
    with inbox.launch_lock(root):
        _reconcile_claims(root, db_path)
        gcount, _, active = _active_counts(root, db_path)
        paused = inbox.pause(root)
        # CUPO-MAQUINA: la decisión la toma el núcleo (tope global + parte
        # justa). `gcount` sigue siendo solo el conteo local para el log.
        gestion = inbox._gestion_de(root) or os.path.dirname(os.path.abspath(root))
        puede, _razon = wake_nucleo.puede_lanzar(gestion, tope=MAX_GLOBAL,
                                                  vivos_local=gcount, db_path=db_path)
        if not puede:
            # El tope lleno salía sin rastro: el diagnóstico del 2026-11-23
            # tomó media hora. Anota el conteo y los «desconocido» que lo
            # inflan, una sola vez mientras el conteo no cambie.
            desconocidos = sum(
                1 for e in active
                if wake_nucleo.estado_pedido(e, root, db_path) == "desconocido")
            _tick_cupo_lleno(root, gcount, desconocidos)
            return None
        entry = None
        for candidate in _load_queue(root):
            if paused and candidate.get("pm") != paused["owner"]:
                continue
            # Con la cuota agotada el harness se omite sin invocarlo; el motivo
            # va al log una vez por tick, nunca al buzón (el aviso ya salió).
            nombre = candidate.get("harness") or PROPIO
            if wake_nucleo.cuota_hasta(root, nombre) is not None:
                if nombre not in cuota_vista:
                    cuota_vista.add(nombre)
                    _tick_skip(root, f"cuota {nombre} agotada; se omite el harness")
                continue
            # Un harness sin puerto que sepa lanzar no lanza: queda blocked y avisa al PM.
            error = None
            try:
                _puerto(candidate, root)
            except (LookupError, ValueError) as exc:
                error = (f"harness desconocido {candidate.get('harness')!r}: {exc}; "
                         "reencola el pedido sin harness o con uno que tenga puerto")
            if error:
                if candidate.get("status") != "blocked" or candidate.get("error") != error:
                    candidate.update(status="blocked", error=error)
                    inbox.write_request(candidate["_path"], candidate)
                    _notify_launch_error(root, candidate, error)
                continue
            # LANZAR-SIN-GUARD: un harness sin GUARD no lanza devs, antes de
            # crear el worktree: queda blocked y avisa al PM (misma forma que
            # el harness desconocido de arriba). opencode (PROPIO) no cambia.
            rechazo = _rechazo_sin_guard(candidate.get("harness") or PROPIO)
            if rechazo is not None:
                if candidate.get("status") != "blocked" or candidate.get("error") != rechazo:
                    candidate.update(status="blocked", error=rechazo)
                    inbox.write_request(candidate["_path"], candidate)
                    _notify_launch_error(root, candidate, rechazo)
                continue
            rechazo = _rechazo_entrega_en_cola(root, candidate, gestion)
            if rechazo is not None:
                if candidate.get("status") != "blocked" or candidate.get("error") != rechazo:
                    candidate.update(status="blocked", error=rechazo)
                    inbox.write_request(candidate["_path"], candidate)
                    _notify_launch_error(root, candidate, rechazo)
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


def _stream_run(cmd: list[str], text: str, repo: str, on_session, parse) -> tuple[str, str, int]:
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
                                stdout=subprocess.PIPE, stderr=errors, text=True,
                                # Sesión propia: si el harness del lanzador mata su grupo
                                # al cerrar la llamada, el agente sobrevive.
                                start_new_session=True)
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


def _leyendo_salida(ejecutar):
    """Además del stream en vivo, lee el id de las líneas de salida que devuelve el ejecutor."""
    def corre(cmd, text, repo, on_session, parse):
        out, err, code = ejecutar(cmd, text, repo, on_session, parse)
        for line in (out or "").splitlines():
            sid = parse(line)
            if sid:
                on_session(sid)
        return out, err, code
    return corre


def _launch_entry(root: str, entry: dict, opencode_bin: str | None, runner, db_path: str | None = None) -> str | None:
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
        harness = _puerto(entry, root)
        pedido = {"buzon": f"dev-{entry['ticket']}", "rol": "dev", "ticket": entry["ticket"], "padre": None,
                   "directorio": entry["directory"], "prompt": prompt_text, "titulo": entry["title"],
                   "modelo": gestion.modelo(entry["project"], entry.get("harness") or PROPIO),
                   "binario": opencode_bin, "al_observar": observed,
                   "harness": entry.get("harness") or PROPIO,
                   "ejecutar": _leyendo_salida(
                       _stream_run if runner is None else lambda cmd, text, repo, on, parse: runner(cmd, text))}
        cli_attempted = True
        try:
            harness.lanzar(pedido)
        except puerto.CuotaAgotada as e:
            # El CLI ni arrancó: devolver el pedido a la cola y pausar el
            # harness. Al vencerse la marca se reencola con su línea y prompt.
            nombre = e.harness or entry.get("harness") or PROPIO
            with inbox.launch_lock(root):
                entry.update(status="pending", error=None)
                entry.pop("launcher_pid", None)
                inbox.write_request(entry["_path"], entry)
                destino = entry["_path"].removesuffix(".claim") + ".json"
                os.rename(entry["_path"], destino)
                entry["_path"] = destino
            wake_nucleo.atender_cuota(root, nombre, e.reanudar)
            _tick_skip(root, f"cuota {nombre} agotada; pedido {entry['id']} devuelto a la cola")
            return None
        except RuntimeError:
            recovered = _fallback_session_id(db_path, entry)
            if not recovered:
                raise
            observed(recovered)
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


def _notify_launch_error(root: str, entry: dict, msg: str) -> None:
    try:
        inbox.send(root, (entry.get("pm") or roles.po(root)), "lanzador", f"[bloqueo] {entry.get('ticket')}: {msg}")
    except Exception:
        pass


def _reap_failed(root: str, db_path: str | None = None) -> None:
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
            inbox.send(root, (e.get("pm") or roles.po(root)), "lanzador", f"[bloqueo] {e.get('ticket')} dev {sid} murió sin reportar: {err}")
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

# LANZAR-AUTO: apagado de emergencia del lanzamiento automático. Con este
# archivo presente no se encola nada automático (el manual sigue igual).
AUTO_OFF = ".lanzar-auto-off"


def auto_apagado(root: str) -> str | None:
    """Motivo por el que el automático no corre, o None si puede correr.

    El archivo `.lanzar-auto-off` o una `.pausa` vigente lo detienen: aviso,
    no permiso, el automático nunca discute una pausa.
    """
    if os.path.exists(os.path.join(root, AUTO_OFF)):
        return f"{AUTO_OFF} presente"
    pausa = inbox.pause(root)
    if pausa is not None:
        dueno = pausa.get("owner")
        return f"pausa vigente de {dueno}" if dueno else "pausa vigente sin dueño"
    return None


def _harness_de_pm(root: str, pm: str) -> str | None:
    """Harness vigente del rol (el registro de su sesión), o None (el del servicio)."""
    entrada = pm_sessions.registry(root).get(pm)
    if isinstance(entrada, dict):
        return entrada.get("harness") or None
    return None


def _ruta_ticket(gestion_dir: str, ticket: str) -> str | None:
    rutas = sorted(glob.glob(os.path.join(gestion_dir, "epic-*", "tickets", ticket + ".md")))
    return rutas[0] if rutas else None


def _prompt_propio(gestion_dir: str, ticket: str) -> str | None:
    """Prompt propio del ticket en `prompts/` (convención `epic-*/prompts/<T>-dev.md`)."""
    rutas = sorted(glob.glob(os.path.join(gestion_dir, "epic-*", "prompts", ticket + "-dev.md")))
    return rutas[0] if rutas else None


def _esperado_canonico(gestion_dir: str, ticket: str) -> str | None:
    """Reporte esperado con la misma forma que `inbox._infer_expected`
    (`<epic>/reports/<T>.md`, relativo a gestión)."""
    ruta = _ruta_ticket(gestion_dir, ticket)
    if ruta is None:
        return None
    return os.path.join(os.path.basename(os.path.dirname(os.path.dirname(ruta))),
                        "reports", ticket + ".md")


def _prompt_canonico(root: str, gestion_dir: str, ticket: str, archivos: list) -> str:
    """Escribe el prompt canónico del lanzamiento automático y devuelve su ruta.

    Lleva la ruta del ticket, el reporte esperado, D-26b y las reglas de la
    skill. Vive en `.lanzar/prompts-auto/`: es del lanzador, no del ticket.
    """
    ruta_ticket = _ruta_ticket(gestion_dir, ticket) or os.path.join(gestion_dir, ticket + ".md")
    esperado = _esperado_canonico(gestion_dir, ticket) or f"epic-?/reports/{ticket}.md"
    raiz_repo = os.path.dirname(ADAPTERS)
    texto = (
        f"TO: dev-{ticket}\n\n"
        "Sesión nueva, un solo encargo, one-shot. No tienes memoria de trabajo anterior: "
        "todo lo que necesitas está en los archivos que cita este prompt.\n\n"
        f"1. Lee el ticket: {ruta_ticket}. Es la única fuente de la tarea. "
        f"Archivos de la tarea: {', '.join(archivos) if archivos else '(los que declare el ticket)'}.\n"
        f"2. Lee las reglas de la skill en {raiz_repo}/SKILL.md y "
        f"{raiz_repo}/references/prompts.md antes de empezar (reporte, fila reported, aviso al PM).\n"
        "3. Entrega (D-26b): corre solo los tests de tus Files; haz commit de tus archivos; "
        f"escribe {gestion_dir}/{esperado} citando el SHA (`git rev-parse HEAD`) y regístralo con "
        "`dev_worktree.py entregar` antes de declarar reported; cita en el reporte la fila del gate "
        "(gates.jsonl) con corridos, fallidos y errores. Sin el SHA y sin esa fila, la entrega no vale.\n"
        "4. Prohibido: push, PR, merge o preview; publicar; cambiar modelo o configuración; "
        "leer sets ocultos. Lo que necesite sesión va en `## Qué mirar con sesión` del reporte.\n"
        "5. Al terminar avisa a tu PM por buzón citando ticket y ruta del reporte. "
        "Si algo del gate parece necesitar cambio: STOP y reporta.\n"
    )
    qdir = qdir_of(root)
    os.makedirs(os.path.join(qdir, "prompts-auto"), exist_ok=True)
    ruta = os.path.join(qdir, "prompts-auto", ticket + "-auto.md")
    with open(ruta, "w", encoding="utf-8") as f:
        f.write(texto)
    return ruta


def lanzar_auto(root: str, project: str | None = None, db_path: str | None = None) -> list[str]:
    """Un barrido del lanzamiento automático (LANZAR-AUTO F2).

    Pide la ÚNICA lista `lanzables(gestion)` y por cada resultado con `motivo`
    None, mientras haya cupo, encola el pedido de dev para el PM dueño, con
    el harness vigente de su rol y prompt canónico (o el propio del ticket en
    `prompts/`). Máximo `lanzar_auto_por_tick` por tick. Sin regla de
    elegibilidad propia: todo filtro vive en `lanzables()`. Avisa (no pide
    permiso) al PM dueño y al PO, y marca cada pedido con `auto: true` para
    que quede en la fila de `.lanzar/log`. Retorna los ids encolados.
    """
    import lanzables  # noqa: E402  # perezoso: inbox importa lanzables, mismo patrón
    import umbrales  # noqa: E402
    if auto_apagado(root) is not None:
        return []
    gestion_dir = inbox._gestion_de(root)
    if gestion_dir is None or not project:
        return []
    try:
        candidatos = lanzables.lanzables(gestion_dir)
    except Exception:
        return []
    total, _, _ = _active_counts(root, db_path)
    puede, _razon = wake_nucleo.puede_lanzar(gestion_dir, tope=MAX_GLOBAL)
    encolados = []
    for cand in candidatos:
        if len(encolados) >= umbrales.lanzar_auto_por_tick:
            break
        if not isinstance(cand, dict) or cand.get("motivo") is not None:
            continue
        ticket, pm = cand.get("ticket"), cand.get("pm")
        if not ticket or not pm:
            continue
        if not puede:
            break
        prompt = _prompt_propio(gestion_dir, ticket) or _prompt_canonico(
            root, gestion_dir, ticket, cand.get("files") or [])
        try:
            qid = inbox.lanzar(root, pm, ticket, prompt, sender="lanzador",
                               project=project, harness=_harness_de_pm(root, pm))
        except ValueError:
            continue  # en cola, en vuelo o congelado: el próximo tick reevalúa
        ruta = os.path.join(qdir_of(root), qid + ".json")
        try:
            with open(ruta, encoding="utf-8") as f:
                pedido = json.load(f)
            pedido["auto"] = True
            if not pedido.get("expected"):
                esperado = _esperado_canonico(gestion_dir, ticket)
                if esperado:
                    pedido["expected"] = esperado
            inbox.write_request(ruta, pedido)
        except OSError:
            pass
        motivo = f"lanzable: PM inactivo, cupo {total}/{MAX_GLOBAL}, sin solape"
        aviso = f"[aviso] {ticket} lanzamiento automático para {pm}: {motivo}"
        for destino in (pm, roles.po(root)):
            try:
                inbox.send(root, destino, "lanzador", aviso)
            except Exception:
                pass
        encolados.append(qid)
    return encolados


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


# Firma del último aviso de «cupo lleno». Vive en disco, no en memoria: el
# tick corre en un proceso nuevo cada minuto y debe reconocer su propia línea.
CUPO_LLENO_ESTADO = ".cupo-lleno"


def _tick_cupo_lleno(root: str, conteo: int, desconocidos: int) -> None:
    """Anota el tope lleno en tick.log solo cuando el conteo cambió.

    `try_launch_one` salía sin escribir nada cuando el cupo estaba lleno; el
    diagnóstico del incidente del 2026-11-23 tomó media hora por eso. La firma
    incluye los «desconocido» porque son los que inflan el conteo.
    """
    firma = f"{conteo}/{desconocidos}"
    ruta = os.path.join(qdir_of(root), CUPO_LLENO_ESTADO)
    try:
        with open(ruta, encoding="utf-8") as f:
            anterior = f.read().strip()
    except OSError:
        anterior = None
    if anterior == firma:
        return
    _tick_skip(root, f"cupo lleno {conteo}/{MAX_GLOBAL}; {desconocidos} en desconocido")
    try:
        os.makedirs(qdir_of(root), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(firma)
    except OSError:
        pass


def _recorta_tick_log(path: str, tope: int = TICK_LOG_MAX_LINES) -> None:
    """Recorta tick.log a las últimas `tope` líneas (best-effort:
    dos ticks pueden recortar a la vez; perder una línea de este log de
    depuración es aceptable, crecer sin cota no). `carga.py` reusa este
    recorte con su propio tope: no copiarlo."""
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
    if len(lineas) > tope:
        try:
            with open(path, "w", encoding="utf-8") as f:
                f.writelines(lineas[-tope:])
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
    # CARGA-MAQUINA: el líder anota una fila por minuto (también cuando el
    # tick sale por otro tick en curso o candado tomado); nunca rompe el tick.
    try:
        carga.registrar(root)
    except Exception:
        pass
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
        # LANZAR-AUTO: el automático encola lo lanzable antes del despacho;
        # nunca tumba el tick manual (el automático que falla se salta).
        try:
            lanzar_auto(root, project=args.project)
        except Exception:
            pass
        # daemon: watch queue dir and launch
        # Sin sleep en loop: usa watch con polling interval del plugin; aquí solo hace un intento
        sid = try_launch_one(root, project=args.project, cuota_vista=set())
    finally:
        guard.close()
    if sid:
        print(sid)
    else:
        print("nada para lanzar o topes llenos")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
