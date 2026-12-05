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

from core import main as refmain
from core import paths as _paths  # rutas del repo: sin __file__ propio tras el movimiento
import datetime
import glob
import inspect
import json
import os
import re
import select
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, str(_paths.SCRIPTS))
import launcher.load as carga  # noqa: E402
import core.config as gestion  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import launcher.dev_drainer as drenador_dev  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.projects as proyectos  # noqa: E402
from core import turn, hash_tree, session_archive as archivo_sesiones  # noqa: E402
import core.roles as roles, messaging.routing as ruteo  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
import launcher.deadline_tick as tick_plazo  # noqa: E402
from launcher import reservas  # noqa: E402  (LANZADOR-SIN-INCIERTO: política de reservas)
from launcher.deadline_tick import _json_acotado  # noqa: E402,F401  (lo usa el adapter vía núcleo)
from messaging.store import (proyectar_recibo, escribir_estado, abrir_estado,  # noqa: E402
                                 crear_dir_estado, mover_estado, borrar_estado)  # RUST-25: único escritor
from worktree import open_pr as abrir_pr  # noqa: E402  # RETRY-MISMA-PR: rama de la PR en el lanzamiento
from worktree import state as nucleo; from worktree import delivery as entrega  # CORTE-CAPAS-ENTRADAS: primitivas antes en dev_worktree; ídem: prepare
from worktree import reviewer  # REVISOR-UNA-VUELTA: worktree de solo lectura en el head exacto
from core.paths import TICK_LOCK, queue_dir as qdir_of  # noqa: E402 (COLA-RUTA-EN-CORE)
# CORTE-CAPAS-CORE: recorte y topes bajaron a capa 0; mismo objeto, sin copia.
from core.consumer import (TICK_LOG_MAX_LINES, _TICK_LOG_TRIM_BYTES,
                        recorta_log as _recorta_tick_log)  # noqa: E402

# TICK-MODULO-UNICO: el núcleo se registra como `lanzar` para que cualquier
# nombre de carga vea esta copia y no aparezca otra sin configurar.
sys.modules["launcher.launch"] = sys.modules["lanzar"] = sys.modules[__name__]
MAX_GLOBAL = wake_nucleo.MAX_GLOBAL  # un solo tope, definido en el nucleo
_REPO = str(_paths.REPO)
ADAPTERS = puerto._dir_adapters()  # CIERRE: la ruta la conoce solo el puerto
CAMPOS_REGISTRO = ("pm", "ticket", "prompt", "from", "id", "expected", "retry", "title", "project", "directory", "branch", "base", "gestion", "isolation", "linea", "harness", "perfil", "auto", "rama_pr", "pr_retry")  # RETRY-PERSISTE-RAMA: abrir_pr escribe las dos últimas; entregar las lee del registro; CAZA-BUGS-MUSE añade `perfil` a la misma fila
def propio(project: str | None = None) -> str:
    """Harness por defecto: lo declara la config; sin declaración, falla cerrado."""
    nombre = roles.harness("dev", project or _REPO) or roles.harness("dev", _REPO)
    if not nombre:
        raise ValueError("harness por defecto del rol dev no declarado en la config del proyecto")
    return nombre

# LANZAR-PARALELO (dueño M-1610, PO M-1612): tick.log sin rotación llegó a
# 1.025.714 líneas / 61 MB ("no es líder" a cientos por minuto). N = 2000:
# el plugin corre 1 tick cada 60 s (inbox.js), así que 2000 líneas ≈ 33 h de
# historia, suficiente para depurar el incidente de ayer; aun con líneas de
# 500 B el archivo no pasa de ~1 MB.
# TICK_LOG_MAX_LINES y `_TICK_LOG_TRIM_BYTES` viven en `core.consumer` junto
# con el recorte; este módulo los reexporta para los tests y los dobles.

# Plazo del ARRANQUE del CLI (_stream_run): si en 300 s no anuncia su sessionID,
# se mata para no retener el turno. El drenador separado NO aplica este plazo:
# un dev sano dura 10-60 min y debe correr hasta EOF (DRENADOR-PLAZO).
_LIMITE_CLI_S = 300; _REINTENTOS_INICIO = 2  # tope de devoluciones automáticas


def _dev_config(project: str | None = None) -> tuple[str, str | None]:
    """Harness/modelo del rol dev: gana el pedido; sin él, el de la config."""
    harness, modelo = roles.harness_modelo("dev", project)
    defecto = propio(project)
    return harness or defecto, modelo


def log_path(root: str) -> str:
    return os.path.join(qdir_of(root), "log")


def _puerto(pedido: dict, root: str, **opciones):
    """Adapter del harness del pedido, o LookupError si no sabe lanzar.

    `opciones` (p. ej. la DB de prueba) se pasa solo al `crear` que la acepta:
    el núcleo no conoce la firma de cada adapter.
    """
    nombre = pedido.get("harness") or _dev_config(pedido.get("project") or root)[0]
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


def _rechazo_sin_guard(nombre: str, project: str | None = None, rol: str | None = None) -> str | None:
    # REVISOR-UNA-VUELTA: el revisor trae su propia guarda (solo veredicto) y no
    # ejecuta código del pedido: no necesita la capacidad GUARD del harness.
    """Harness sin GUARD: rechaza; el declarado en la config no cambia."""
    defecto = propio(project)
    if (nombre or defecto) == defecto or rol == "revisor":
        return None
    estado = puerto.cargar(ADAPTERS, nombre).MATRIZ.get(puerto.GUARD, {})
    if estado.get("estado") == "verificado":
        return None
    ticket = estado.get("ticket") or estado.get("motivo") or "el ticket pendiente de GUARD de este adapter"
    return (f"{nombre}: su puerto no declara la capacidad guard "
            f"(la cubre {ticket}); no se lanza sin guard")


def _load_queue(root: str) -> list[dict]:
    qdir = qdir_of(root)
    out = []
    for p in glob.glob(os.path.join(qdir, "*.json")):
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


def _append_log(root: str, entry: dict) -> None:
    if not os.path.isdir(root):  # a stale root: never recreate it
        raise FileNotFoundError(f"no existe el buzón {root}")
    crear_dir_estado(qdir_of(root))
    with abrir_estado(log_path(root), "a", encoding="utf-8") as f:
        f.write(json.dumps(entry, ensure_ascii=False) + "\n")


# LINEA-CIERRE-LIMPIO punto 4: commits de línea que nombran ticket.
_INTEGRA_RE = re.compile(r"^(?:Reintegra|Integra|Revierte integra) ([A-Za-z0-9][A-Za-z0-9._-]*)\b")


def _ticket_de_subject(subject: str) -> str | None:
    """Ticket del commit de línea (`Integra T (pedido)`); None si no trae."""
    m = _INTEGRA_RE.match(subject)
    return m.group(1) if m else None


def _main_linea(project: str) -> str:
    """Main contra el que se mide «fuera de main»: solo el ref remoto, nunca el local."""
    sha_main = refmain.sha(project)
    if not sha_main:
        raise ValueError("sin " + refmain.REMOTO + ": no se puede verificar la línea")
    return sha_main


def exigir_linea_para_lanzar(root: str, name: str) -> dict:
    """Antes de crear un pedido en una línea open, su rama no debe traer
    commits de tickets `dropped` o `closed` fuera de main: es código que el
    dueño ya descartó y la próxima PR se lo llevaría (LINEA-CIERRE-LIMPIO
    punto 4). Si los trae, rechaza con el comando para descartar la línea.
    Devuelve el registro de la línea.
    """
    import board.status as status  # noqa: E402
    ln = nucleo.line(root, name)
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
            filas = status._filas(ln.get("gestion") or "", ticket)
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
    # UNA-PR-POR-PEDIDO-RETRY: el retry nace aquí sin `encolado`; sin los campos,
    # `rama_de_pr` no lo ve vivo tras el `superseded` y abre PR nueva. `id` va aparte.
    campos = {k: entry[k] for k in CAMPOS_REGISTRO if k in entry and k != "id"}
    proyectar_recibo(root, entry["id"], "lanzado", **campos)  # tomar el pedido
    return sid


def _record_session_locked(root: str, entry: dict, sid: str) -> None:
    if (prior := next((e for e in inbox.launch_records(root) if e.get("id") == entry["id"]), None)) and prior["session"] != sid:
        raise ValueError(f"pedido {entry['id']} asociado a dos sesiones; requiere revisión")
    if not prior:
        record = {k: entry[k] for k in CAMPOS_REGISTRO if k in entry} | dict(ts=datetime.datetime.now().astimezone().isoformat(), session=sid, harness=entry.get("harness") or _dev_config(entry.get("project") or root)[0])
        _append_log(root, record)
        if actual := hash_tree.hash_archivos(entry.get("directory") or entry.get("project") or root):  # the dev cannot register itself
            archivo_sesiones.registrar(os.path.dirname(os.path.abspath(root)), rol=entry.get("rol") or "dev", hash=actual, buzon=entry.get("buzon"), harness=record["harness"], sesion=sid)
    borrar_estado(entry["_path"], falta_ok=True)


def puerto_de_sesion(root: str, entry: dict | None = None, db_path: str | None = None):
    """Puerto de la sesión del pedido; vía pública del motor y del barrido.

    FRONTERA-CERO-OPENCODE: construye el puerto desde datos y pide la primitiva.
    """
    pedido = dict(entry or {})
    pedido.setdefault("harness", propio(entry.get("project") if entry else None))
    return _puerto(pedido, root, db_path=db_path)

_puerto_lecturas = puerto_de_sesion  # alias histórico: tests y reservas

def try_launch_one(root: str, binario: str | None = None, runner=None, db_path: str | None = None, project: str | None = None, cuota_vista=None, estado=None, **legado) -> str | None:
    """Reserva bajo candado; `estado` opcional distingue lanzado/fallo/vacio sin cambiar el retorno."""
    if estado is not None: estado["resultado"] = "vacio"
    binario = binario or next(iter(legado.values()), None)  # alias del nombre anterior
    if not os.path.isdir(root): raise FileNotFoundError(f"no existe el buzón {root}")
    managed = nucleo.metadata(project) if project else None
    if managed:
        project = managed["project"]
    crear_dir_estado(qdir_of(root))
    # Toda marca vencida se reanuda antes de mirar la cola, fuera del candado
    # de lanzamiento (reanudar_cuota toma su propio flock).
    for path in glob.glob(os.path.join(root, wake_nucleo.CUOTA_PREFIJO + "*")):
        nombre = os.path.basename(path)[len(wake_nucleo.CUOTA_PREFIJO):]
        wake_nucleo.reanudar_cuota(root, nombre)
    cuota_vista = cuota_vista if cuota_vista is not None else set()
    with inbox.launch_lock(root):
        reservas._reconciliar_reservas(root, db_path)
        gcount, active = wake_nucleo.vivos_en(root, db_path=db_path)
        paused = inbox.pause(root)
        # CUPO-MAQUINA: la decisión la toma el núcleo (tope global + parte
        # justa). `gcount` sigue siendo solo el conteo local para el log.
        gestion = inbox._gestion_de(root) or os.path.dirname(os.path.abspath(root))
        puede, _razon = wake_nucleo.puede_lanzar(gestion, tope=MAX_GLOBAL, vivos_local=gcount, db_path=db_path)
        if not puede:
            # Tope lleno sin rastro (2026-11-23): anota el conteo y los desconocidos.
            desconocidos = sum(1 for e in active if wake_nucleo.estado_pedido(e, root, db_path) == "desconocido")
            _tick_cupo_lleno(root, gcount, desconocidos)
            return None
        entry, cambios = None, []  # los cambios se transitionan fuera del candado
        for candidate in _load_queue(root):
            if paused and candidate.get("pm") != paused["owner"]:
                continue
            # Con la cuota agotada el harness se omite sin invocarlo; el motivo
            # va al log una vez por tick, nunca al buzón (el aviso ya salió).
            nombre = candidate.get("harness") or propio(candidate.get("project") or project or root)
            if wake_nucleo.cuota_hasta(root, nombre) is not None:
                if nombre not in cuota_vista:
                    cuota_vista.add(nombre)
                    _tick_skip(root, f"cuota {nombre} agotada; se omite el harness")
                continue
            # Un solo bloque de rechazo: marca, escribe y avisa una vez.
            error = None
            try:
                _puerto(candidate, root)
            except (LookupError, ValueError) as exc:
                error = f"harness desconocido {candidate.get('harness')!r}: {exc}; reencola el pedido sin harness o con uno que tenga puerto"
            if error is None:
                # LANZAR-SIN-GUARD: sin GUARD queda blocked y avisa, igual que
                # un harness desconocido; el de la config no cambia.
                error = (_rechazo_sin_guard(candidate.get("harness") or nombre,
                                            candidate.get("project") or project,
                                            candidate.get("rol"))
                         or wake_nucleo._rechazo_entrega_en_cola(root, candidate, gestion))
            if error is None:
                candidate["project"] = candidate.get("project") or project
                if candidate["project"]:
                    try:
                        candidate["_prompt_text"] = inbox.read_dev_prompt(candidate["prompt"], candidate["ticket"])
                    except (KeyError, OSError, ValueError) as exc:
                        error = str(exc)
                else:
                    error = "pedido anterior sin proyecto: requiere --repo explícito; no se lanza en gestión"
            if error:
                if candidate.get("status") != "blocked" or candidate.get("error") != error:
                    candidate.update(status="blocked", error=error)
                    escribir_estado(candidate["_path"], candidate)
                    _notify_launch_error(root, candidate, error)
                    cambios.append((candidate, "bloqueado"))
                continue
            entry = candidate
            if entry.get("status") == "blocked": cambios.append((entry, "encolado"))
            break
        if entry is not None:
            claimed = entry["_path"] + ".claim"
            entry.update(status="launching", launcher_pid=os.getpid(), title=reservas._titulo(entry), fase="reservado")
            escribir_estado(entry["_path"], entry)
            mover_estado(entry["_path"], claimed, atomico=False)
            entry["_path"] = claimed
    for pedido, cambio in cambios: proyectar_recibo(root, pedido["id"], cambio)
    if entry is None: return None
    _reap_failed(root, db_path)
    sid = _launch_entry(root, entry, binario, runner, db_path)
    if estado is not None: estado["resultado"] = "lanzado" if sid else "fallo"
    return sid


def _has_close_block(text: str, pm: str) -> bool:
    return ("inbox send" in text or "inbox.py send" in text) and f"--to {pm}" in text


def _close_block(pm: str, root: str, ticket: str, project: str | None = None) -> str:
    # Punto único: relay construye la invocación (mismo argv que el JS vía relayCmdPara)
    return (
        f'\n\n5. Tell the PM: `{turn.cita_para(project or root, "inbox", "send", "--to", pm, "--from", f"dev-{ticket}", root, f"[listo] {ticket} reported: <report path>")}`.\n'
    )


def _ensure_close_block(text: str, pm: str, root: str, ticket: str, project: str | None = None) -> str:
    if _has_close_block(text, pm):
        return text
    return text.rstrip() + _close_block(pm, root, ticket, project)


def _stream_run(cmd: list[str], text: str, repo: str, on_session, parse, vigia=None, env=None) -> tuple[str, str, int]:
    # LANZAR-PARALELO: leer stdout mientras corre ya registraba el ID sin
    # esperar al fin del turno; ahora además SUELTA EL TURNO al sessionID:
    # en cuanto aparece se registra vía on_session y el resto del stream lo
    # drena y cosecha un proceso separado (doble fork, _detach_reap), sin
    # retener TICK_LOCK ni ningún fd del lanzador. El recibo (entrada del log
    # + baja de la cola) se escribe al observar el sessionID, que es lo que
    # libera el cupo y marca "lanzado"; el separado solo evita el SIGPIPE y el
    # zombi, y deja vivir al dev hasta EOF, sin plazo. Sin sessionID el CLI ya
    # terminó: devuelve ("", err, code) para la vía de fallback (base/incierto).
    # stderr va a un archivo temporal para no bloquearse si su pipe se llena.
    with tempfile.TemporaryFile(mode="w+", encoding="utf-8") as errors:
        proc = subprocess.Popen(cmd + [text], cwd=repo, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=errors, text=True, env=env,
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
                    _detach_reap(proc, errors, vigia)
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


def _detach_reap(proc, errors, vigia=None) -> None:
    """El stream del CLI sigue en un proceso separado: drena stdout hasta EOF,
    cosecha el proceso y avisa al `vigia` (`drenador_dev`: cada plazo callado y
    el EOF), sin retener el turno ni ningún candado del padre.
    Sin plazo: el timer que aquí se armaba nunca mataba al dev (el Popen es
    hijo del padre, no del nieto, y poll() confunde ECHILD con "ya murió"),
    y si funcionara mataría devs sanos de 10-60 min (DRENADOR-PLAZO)."""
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
        # Con iter y centinela a propósito: el candado estático de
        # test_lanzar rechaza el bucle con espera en este archivo; así se
        # bloquea en os.read sin pausas.
        def _trozo():
            try:
                while vigia is not None and not select.select([out_fd], [], [], vigia.plazo_s)[0]:
                    vigia.silencio()
                return os.read(out_fd, 65536)
            except OSError:
                return b""
        for _ in iter(_trozo, b""):
            pass
        proc.wait()
        if vigia is not None:
            vigia.eof()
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


def _launch_entry(root: str, entry: dict, binario: str | None, runner, db_path: str | None = None) -> str | None:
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
        abrir_pr.reusar_rama(root, entry)  # retry con PR abierta: rama de esa PR, sin dev/<id nuevo>
        entry.update((reviewer.preparar(root, entry) if entry.get("rol") == "revisor" else entrega.prepare(root, entry)), isolation=1, fase="preparado")
        with inbox.launch_lock(root):
            escribir_estado(entry["_path"], entry)
        # Los prompts anteriores contienen rutas absolutas del checkout compartido.
        # Reescribir solo ese prefijo completo, nunca el repo hermano de gestión.
        prompt_text = re.sub("(" + re.escape(root) + r")(?=/|[\s\"'`]|$)|" + re.escape(entry["project"]) + r"(?=/|[\s\"'`]|$)",
                             lambda match: match.group(0) if match.group(1) else entry["directory"], prompt_text)
        prompt_text = _rutas_de_gestion(prompt_text, entry["gestion"], entry["directory"])
        helper = " ".join(_paths.script("dev_worktree"))
        if entry.get("rol") == "revisor" or nucleo.lane(entry["gestion"], entry["ticket"]) == nucleo.SOLO_LECTURA:
            prompt_text += (f"\n\nTicket de solo lectura ({entry['id']}): lee en {entry['directory']}, base {entry['base']}. "
                            "No hagas commit, push, PR, merge ni preview, y no edites el código. Escribe el reporte en gestión "
                            "y avísale a tu PM con su ruta; el PM lo verifica y cierra con:\n"
                            f"{nucleo.close_sin_merge_command(root, entry['id'])}\n"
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
                            f"El PO registra PR/preview mediante {helper} registrar-preview ({os.path.abspath(str(_paths.ruta('references/pr-preview.md')))}). "
                            "Después ejecuta el cierre único que apaga el preview y retira worktree/rama con gate integrado verde; "
                            "el dev conserva su worktree hasta ese cierre y no crea previews duplicados. "
                            "Los stashes se comparten entre worktrees: no los uses.\n")
        harness = _puerto(entry, root)
        _harness = entry.get("harness") or _dev_config(entry["project"])[0]; _env = puerto.entorno_sin_sesiones(_harness); _rol = entry.get("rol") or "dev"
        _modelo = entry.get("modelo") or gestion.modelo(entry["project"], _harness)
        if not entry.get("harness"):
            _modelo = _modelo or _dev_config(entry["project"])[1]
        pedido = {"buzon": entry.get("buzon") if _rol == "revisor" else f"dev-{entry['ticket']}", "rol": _rol, "ticket": entry["ticket"], "padre": None,
                   "directorio": entry["directory"], "prompt": prompt_text, "titulo": entry["title"],
                   "modelo": _modelo,
                   "binario": binario, "al_observar": observed,
                   "harness": _harness, "perfil": entry.get("perfil"), "expected": entry.get("expected"),
                   "ejecutar": _leyendo_salida(lambda cmd, text, repo, on, parse: _stream_run(
                       cmd, text, repo, on, parse, env=_env, vigia=drenador_dev.Vigia(root, entry, harness, lambda: sid))
                       if runner is None else runner(cmd, text))}
        with inbox.launch_lock(root):
            entry.update(fase="cli", cli_desde=int(time.time())); escribir_estado(entry["_path"], entry)
        cli_attempted = True
        try:
            harness.lanzar(pedido)
        except puerto.CuotaAgotada as e:
            # El CLI ni arrancó: devolver el pedido a la cola y pausar el
            # harness. Al vencerse la marca se reencola con su línea y prompt.
            nombre = e.harness or entry.get("harness") or _dev_config(entry.get("project"))[0]
            with inbox.launch_lock(root):
                entry.update(status="pending", error=None)
                entry.pop("launcher_pid", None)
                escribir_estado(entry["_path"], entry)
                destino = entry["_path"].removesuffix(".claim") + ".json"
                mover_estado(entry["_path"], destino, atomico=False)
                entry["_path"] = destino
            wake_nucleo.atender_cuota(root, nombre, e.reanudar)
            _tick_skip(root, f"cuota {nombre} agotada; pedido {entry['id']} devuelto a la cola")
            return None
        except RuntimeError:
            fallback = getattr(_puerto_lecturas(root, entry, db_path),
                               "_fallback_session_id", None)
            recovered = fallback(db_path, entry) if fallback is not None else None
            if not recovered:
                raise
            observed(recovered)
        return sid
    except Exception as e:
        if not cli_attempted:
            with inbox.launch_lock(root):
                entry.update(status="blocked", error=str(e))
                escribir_estado(entry["_path"], entry)
                mover_estado(entry["_path"], entry["_path"].removesuffix(".claim") + ".blocked", atomico=False)
            _notify_launch_error(root, entry, f"preparación rechazada antes del CLI: {e}. Revisa cualquier worktree conservado.")
            return None
        if sid is None:
            # No hay prueba de que no haya empezado: conservar reserva y bloquear duplicados.
            with inbox.launch_lock(root):
                # Otro lanzador pudo reconciliarlo mientras esperábamos al CLI.
                prior = next((r for r in inbox.launch_records(root) if r.get("id") == entry["id"]), None)
                if prior:
                    return prior["session"]
                entry.update(status="uncertain", error=str(e))
                escribir_estado(entry["_path"], entry)
            _notify_launch_error(root, entry, f"inicio incierto, no reintentar automáticamente: {e}")
        return sid


def _notify_launch_error(root: str, entry: dict, msg: str) -> None:
    accion = entry.get("status") == "blocked"  # única fábrica para toda preparación rechazada
    if accion: msg += f" Corrige y relanza con {turn.cita('inbox', 'lanzar', root, '--pm', str(entry.get('pm')), '--ticket', str(entry.get('ticket')), '--prompt', str(entry.get('prompt') or '<prompt>'), '--retry')}, o descarta con {turn.cita('dev_worktree', 'descartar', root, '--pedido', entry['id'], '--motivo', str(entry.get('error') or msg))}; revisa cualquier worktree conservado."
    try: ruteo.enviar(root, "tecnico" if accion else "resultado", "lanzador", f"{'[encargo]' if accion else '[bloqueo]'} {entry.get('ticket')}: {msg}", pm=entry.get("pm"), ticket=entry.get("ticket"))
    except Exception: pass


def _reap_failed(root: str, db_path: str | None = None) -> None:
    """Si una sesión activa terminó failed sin mandar buzón, avisa al PM."""
    entries = tick_plazo._leer_log_acotado(log_path(root))
    failed_mark = os.path.join(qdir_of(root), ".failed")  # dedup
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
        fallida = getattr(_puerto_lecturas(root, db_path=db_path),
                          "_is_session_failed", None)
        err = fallida(sid, db_path) if fallida is not None else None
        if err:
            try: proyectar_recibo(root, e["id"], "sin_entrega")
            except (ValueError, KeyError): pass  # ya entregó o no tiene recibo
            ruteo.enviar(root, "resultado", "lanzador", f"[bloqueo] {e.get('ticket')} dev {sid} murió sin reportar: {err}", pm=e.get("pm"), ticket=e.get("ticket"))
            seen.add(sid)
    if seen:
        # persist marks
        try:
            with abrir_estado(failed_mark, "w", encoding="utf-8") as f:
                for s in seen:
                    f.write(s + "\n")
        except Exception:
            pass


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
    ruta_ticket = os.path.abspath(_ruta_ticket(gestion_dir, ticket) or os.path.join(gestion_dir, ticket + ".md")); ruta_reporte = os.path.abspath(os.path.join(gestion_dir, _esperado_canonico(gestion_dir, ticket) or f"epic-?/reports/{ticket}.md"))
    skill_md, prompts_md = [os.path.abspath(str(_paths.ruta(r))) for r in ("SKILL.md", "references/prompts.md")]; archivos_citados = [os.path.abspath(str(_paths.REPO / a)) for a in archivos]
    texto = (
        f"TO: dev-{ticket}\n\n"
        "Sesión nueva, un solo encargo, one-shot. No tienes memoria de trabajo anterior: "
        "todo lo que necesitas está en los archivos que cita este prompt.\n\n"
        f"1. Lee el ticket: {ruta_ticket}. Es la única fuente de la tarea. "
        f"Archivos estimados de la tarea: {', '.join(archivos_citados) if archivos_citados else '(los que declare el ticket)'}; Files no es lista cerrada.\n"
        f"2. Lee las reglas de la skill en {skill_md} y {prompts_md} antes de empezar (reporte y aviso al PM).\n"
        "3. Entrega (D-26b): corre los tests de lo que tocaste; haz commit de tus archivos; nombra cada ruta fuera de Files en `## Decisiones fuera del ticket` con una línea de porqué; "
        f"escribe {ruta_reporte} citando el SHA (`git rev-parse HEAD`); regístralo con "
        f"`python3 {os.path.abspath(str(_paths.ruta_vieja('relay')))} dev_worktree entregar`. "
        "Sin el SHA la entrega no vale. Un test nuevo debe fallar en main con una aserción sobre el resultado esperado, no con una excepción ni con un error de import. Si el bug es justo una excepción, el test la captura y verifica el resultado que debería haber.\n"
        "4. Prohibido: push, PR, merge o preview; publicar; cambiar modelo o configuración; "
        "editar `STATUS.md`: el tablero se deriva de tu entrega; leer sets ocultos. "
        "Lo que necesite sesión va en `## Qué mirar con sesión` del reporte.\n"
        "5. Después de entregar avisa a tu PM por buzón con el ticket, el reporte y el `gate_pedido`, "
        "y termina: no esperes el gate; el veredicto del gate le llega al PM. "
        "Si algo del gate parece necesitar cambio: STOP y reporta.\n"
    )
    qdir = qdir_of(root)
    crear_dir_estado(os.path.join(qdir, "prompts-auto"))
    ruta = os.path.join(qdir, "prompts-auto", ticket + "-auto.md")
    with abrir_estado(ruta, "w", encoding="utf-8") as f:
        f.write(texto)
    return ruta


def lanzar_auto(root: str, project: str | None = None, db_path: str | None = None) -> list[str]:
    """Un barrido del lanzamiento automático (LANZAR-AUTO F2).

    Pide la ÚNICA lista `lanzables(gestion)` y por cada resultado con `motivo`
    None, mientras haya cupo, encola el pedido de dev para el PM dueño con su
    `## Prompt dev` (o el propio en `prompts/`) y el harness de su rol. Sin
    esa sección se lanza igual que hoy: con el prompt propio de `prompts/` o
    el canónico. Máximo `lanzar_auto_por_tick` por tick, sin regla propia: todo
    filtro vive en `lanzables()`. Avisa al PM con `lanzado solo: <pedido>`
    (informativo, no lo despierta) y marca el pedido con `auto: true` para
    la fila de `.lanzar/log`. Retorna los ids encolados.
    """
    import board.launchable as lanzables  # noqa: E402  # perezoso: inbox importa lanzables, mismo patrón
    import core.thresholds as umbrales  # noqa: E402
    if auto_apagado(root) is not None:
        return []
    gestion_dir = inbox._gestion_de(root)
    if gestion_dir is None or not project:
        return []
    try:
        candidatos = lanzables.lanzables(gestion_dir, avisar=True)
    except Exception:
        return []
    total, _ = wake_nucleo.vivos_en(root, db_path=db_path)
    # Sin cupo ni siquiera se lee STATUS: el conteo ya está hecho y `lanzables()`
    # conserva la decisión fina (parte justa y demanda de otras gestiones).
    if total >= MAX_GLOBAL:
        return []
    encolados = []
    for cand in candidatos:
        if len(encolados) >= umbrales.lanzar_auto_por_tick:
            break
        if not isinstance(cand, dict) or cand.get("motivo") is not None:
            continue
        ticket, pm = cand.get("ticket"), cand.get("pm")
        if not ticket or not pm:
            continue
        dev = lanzables.prompt_dev(gestion_dir, ticket)
        prompt = _prompt_propio(gestion_dir, ticket)
        if prompt is None:
            if dev is None:
                # Sin `## Prompt dev`: se lanza igual que hoy, con el canónico.
                prompt = _prompt_canonico(
                    root, gestion_dir, ticket, cand.get("files") or [])
            else:
                qdir = os.path.join(qdir_of(root), "prompts-auto")
                crear_dir_estado(qdir)
                prompt = os.path.join(qdir, ticket + "-dev.md")
                with abrir_estado(prompt, "w", encoding="utf-8") as f:
                    f.write(dev)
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
            escribir_estado(ruta, pedido)
        except OSError:
            pass
        try:
            aviso = f"[aviso] lanzado solo: {qid}"
            ruteo.enviar(root, "resultado", "lanzador", aviso, pm=pm, ticket=ticket)
        except Exception:
            pass
        encolados.append(qid)
    return encolados


def _candado_path(root: str) -> str:
    """El mismo archivo que protege inbox.launch_lock (sin tocar inbox.py)."""
    return os.path.join(qdir_of(root), ".lanzar.lock")


def _try_flock(path: str):
    """Alias fino al flock NB de la primitiva; lo dobla `test_tick_plazo`."""
    import core.consumer as consumidor
    return consumidor.try_flock(path)


def _tick_skip(root: str, motivo: str) -> None:
    """El tick no se encola: anota el motivo en el log e informa por stdout."""
    linea = (f"{datetime.datetime.now().astimezone().isoformat(timespec='seconds')}"
             f" tick omitido: {motivo}")
    try:
        crear_dir_estado(qdir_of(root))
        p = os.path.join(qdir_of(root), TICK_LOG)
        with abrir_estado(p, "a", encoding="utf-8") as f:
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
        crear_dir_estado(qdir_of(root))
        with abrir_estado(ruta, "w", encoding="utf-8") as f:
            f.write(firma)
    except OSError:
        pass





def tick(root: str, project: str | None = None) -> str | None:
    """El consumidor 'lanzar' corre bajo la primitiva; lo llaman CLI y fondo."""
    import core.consumer as consumidor
    crear_dir_estado(qdir_of(root))
    resultado = tick_plazo.adquirir_tick(
        root, avisar=lambda motivo: _tick_skip(root, motivo),
        tomar_flock=lambda: _try_flock(os.path.join(qdir_of(root), TICK_LOCK)))
    if resultado is None: return None
    arriendo, guard = [resultado[0]], resultado[1]  # plazo renovable por paso; flock una vez
    soltado = []

    def soltar_arriendo():
        if not soltado: soltado.append(tick_plazo.borrar_arriendo(root, os.getpid(), arriendo[0]))

    try:
        sonda = _try_flock(_candado_path(root))  # M-1004: nunca re-adquiere
        if sonda is None:
            _tick_skip(root, "candado de lanzamientos tomado")
            return None
        sonda.close()

        def trabajar():
            # LANZAR-AUTO: encola lo lanzable; un fallo del automático no tumba la pasada.
            try:
                lanzar_auto(root, project=project)
            except Exception:
                pass
            sid = None  # drena mientras haya cupo; sin esperar al dev
            while True:
                tick_plazo.renovar_arriendo(root, arriendo)  # cada intento con plazo propio
                intento = {}
                nuevo = try_launch_one(root, project=project, cuota_vista=set(), estado=intento)
                if intento.get("resultado") == "fallo":
                    continue  # ya marcado: siguiente candidato
                if not nuevo:
                    return sid
                sid = nuevo

        return consumidor.correr(
            "lanzar", root, trabajar,
            relanzar=lambda: proyectos.suelto("lanzar", root),
            ruta_candado=os.path.join(qdir_of(root), TICK_LOCK), log=os.path.join(qdir_of(root), TICK_LOG),
            ocupado="otro tick en curso", soltar=guard.close if guard is not None else None,
            soltar_plazo=soltar_arriendo)
    finally:
        soltar_arriendo()  # red de seguridad: `correr` ya lo hizo antes de relanzar
        if guard is not None: guard.close()


def main(argv: list[str]) -> int:
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root")
    parser.add_argument("--repo", dest="project")
    args = parser.parse_args(argv)
    root = os.path.abspath(args.root)
    if not os.path.isdir(root):
        raise FileNotFoundError(f"no existe el buzón {root}")
    # FONDO-A-EVENTOS: lo lanza cada evento (`proyectos.suelto`); el flock del
    # consumidor es el único exclusor. Los lanzamientos los encadena `correr`.
    project = args.project or next((e["project"] for e in inbox.launch_records(root)
                                    if os.path.isdir(e.get("project") or "")), None)
    try:  # decisión del dueño (c): sincroniza STATUS antes del tick
        import board.status as status
        status.sincronizar(os.path.dirname(root))
        carga.registrar(root)  # historia de carga: solo en el lanzamiento
    except (Exception, SystemExit) as exc:
        print(f"sincronizar: error ({exc})", file=sys.stderr)
    print(tick(root, project=project) or "nada para lanzar o topes llenos")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
