#!/usr/bin/env python3
"""One mailbox per PM so they can tell each other what they need to know (references/inbox.md).
Each inbox/<PM>.md is one row per message; the last cell is `unread` until `ack`. `pending` is injected in
PM turns, `check` flags unread mail and runs the diagnostic; see --help for send/read/ack/hook/lanzar. Exit: 0
ok, 1 flagged, 2 usage error.
"""
from __future__ import annotations

from core import main as refmain, paths as _paths, reposo
from core.receipt_contract import argv_relay_puente
import argparse
import contextlib
import datetime
import json
import os
import re
import sys
import subprocess

import gate.queue as gate_cola, core.projects as proyectos, core.roles as roles, messaging.recipient as destino_valido, messaging.resuelto as resuelto  # AVISO-OBSOLETO-SE-CIERRA
from messaging import reposo_macos, unregistered  # CORTE-CAPAS-CORE / RELOJ-SIN-REPOSO R3: adaptador del sistema fuera del núcleo
from core.records import sesiones, FINAL, LANZAR_DIR, launch_records, line as leer_linea, recibos as leer_recibos  # CORTE-CAPAS-MAILBOX
from core.lecturas import alarma_servicio, items_nuevos, procesos_en_worktree  # CORTE-CAPAS-MAILBOX
import messaging.routing as ruteo
import core.thresholds as umbrales
import messaging.to_owner as al_dueno

try:
    import core.config as gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore

# ESTRUCTURA-CORTE-INBOX: una sola definición por primitiva; esta fachada
# reexporta la API pública sin que ningún llamador cambie.
from messaging.store import (  # noqa: E402
    Message, HEADER, NAME, ROW, CELL, FMT, AVISO_IMPERATIVOS, DECISION_RE,
    BLOQUEO_RE, SISTEMA, ETIQUETAS, ETIQUETA_RE, DESPIERTAN, INFORMATIVAS,
    despierta, aviso_no_respuesta, now, path_of, parse, messages, mailboxes,
    _aviso_imperativo, ARCHIVED, _archived_max, mailbox_arg, ensure_mailbox,
    pause, named_mailbox, _locked_update, send, ack, ack_propio,
    _linea_mensaje, read, gestion_de as _gestion_de, estado_celda as _estado)
from messaging.launch_queue import (  # noqa: E402
    pending, age_hours, _infer_expected, write_request, devs_procesados,
    status_recibo, pedido_abierto, _review_pending, read_dev_prompt, lanzar,
    sesiones_puerto, sesiones_puerto as _sesiones_puerto,
    turno_puerto, estado_puerto, estado_puerto as _estado_puerto, ms_de)
from core import rust_puente  # noqa: E402


def _notice(carga: dict) -> dict:
    """Pure routing/authorization/identity decisions live in `relay notice` (RUST-31)."""
    return rust_puente.llamar("notice", carga)


# --- Identidad por registro (RUST-31): mudado desde `messaging.identity`
# (borrado). La decisión vive en `relay-avisos::identidad::desde_sesion`;
# aquí solo se juntan los reclamos (env, título, última lectura) como antes.
def plain(name: str) -> str:
    """`PM-auditoría` y `PM-auditoria` son el mismo buzón: los prompts traen tilde, los archivos no."""
    return str(_notice({"op": "identidad.plain", "nombre": name or ""})["plano"])


def destinatario_de(prompt: str) -> str | None:
    """Identidad explícita en el primer prompt: TO: <buzón> o Eres PM-<línea>."""
    return _notice({"op": "identidad.destinatario", "prompt": prompt or ""}).get("buzon")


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


def texto_usuario(fila) -> str:
    """El texto que la persona escribió, en la forma neutral que entrega el puerto."""
    try:
        datos = json.loads(fila[0]) if fila else {}
    except (ValueError, TypeError):
        return fila[0] if fila else ""
    if not isinstance(datos, dict):
        return ""
    partes = datos.get("content") if isinstance(datos.get("content"), list) else []
    return datos.get("text") or "".join(c.get("text", "") for c in partes if isinstance(c, dict))


def firmantes_de(turno: dict) -> set[str]:
    """Nombres con que la sesión firma sus envíos, según lo que el puerto observó."""
    firma = re.compile(r"inbox\.py\s+send\b[^\n;&|]*?--from[=\s]+[\"']?([\w.-]+)")
    out = set()
    for valor in (turno.get("firmantes") or []):
        if "--from" in valor:
            out.update(plain(n) for n in firma.findall(valor))
        else:
            out.add(plain(valor))
    return out


_TITULO_PM = re.compile(r"^\s*(PO|PM-[\w.-]+)")


def _titulo_sesion(root: str, sesion: str, db_path: str | None = None) -> str | None:
    """El buzón que la sesión reclama por su título, o None.

    Solo cuenta si nombra un buzón gestionado (`PM-*`, `PO`).
    """
    titulo = None
    for s in sesiones_puerto(root):
        if s.get("id") == sesion:
            titulo = s.get("titulo")
            break
    if not titulo:
        return None
    m = _TITULO_PM.match(str(titulo))
    if not m:
        return None
    buzon = plain(m.group(1))
    return buzon if roles.es_buzon_gestionado(buzon) else None


_READ = re.compile(r"inbox\.py\s+read\s+(?P<root>\"[^\"]+\"|'[^']+'|\S+)\s+(?P<pm>[\w.-]+)(?![\w.-])")


def _buzon_por_sesion(root: str, sesion: str, db_path: str | None = None) -> tuple[str | None, bool]:
    """(último buzón propio leído, identidad conocida) desde `ultimo_turno` del
    puerto; una lectura de revisión no cuenta si hay identidad. Sin puerto,
    (None, False)."""
    sesion = (sesion or "").strip()
    if not sesion:
        return None, False
    turno = turno_puerto(root, sesion)
    if not turno:
        return None, False
    a = destinatario_de(turno.get("primer_prompt") or turno.get("prompt") or "")
    permitidos = ({a} if a else set()) | firmantes_de(turno)
    real = os.path.realpath(root)
    cajas = set(mailboxes(root))
    cwd = turno.get("directorio") or ""
    for s in sesiones_puerto(root):
        if s.get("id") == sesion and s.get("directorio"):
            cwd = s["directorio"]
            break
    for cmd in reversed(turno.get("shell") or []):
        if not isinstance(cmd, str):
            continue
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


def _reclamos(root: str, sesion: str) -> list[str]:
    """Reclamos normalizados de buzón (env, título, última lectura)."""
    reclamos: list[str] = []
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env and roles.es_buzon_gestionado(plain(env)):
        reclamos.append(plain(env))
    try:
        titulo = _titulo_sesion(root, sesion)
    except Exception:
        titulo = None
    if titulo and titulo not in reclamos:
        reclamos.append(titulo)
    try:
        leido, _ = _buzon_por_sesion(root, sesion)
    except Exception:
        leido = None
    if leido and roles.es_buzon_gestionado(plain(leido)) and plain(leido) not in reclamos:
        reclamos.append(plain(leido))
    return reclamos


def relevo_estado(root: str, sesion: str, db_path: str | None = None) -> tuple[str, str | None, str | None]:
    """(estado, buzon, vigente): `vigente`, `relevada` o `ajena`.

    El registro decide (RUST-31); el reclamo sale del env, el título o la
    última lectura. Sin base o con falla, `ajena`."""
    sesion = (sesion or "").strip()
    if not sesion:
        return ("ajena", None, None)
    try:
        records = sesiones(root)
    except Exception:
        return ("ajena", None, None)
    salida = _notice({"op": "identidad.desde_sesion", "sesion": sesion,
                      "reclamos": _reclamos(root, sesion), "registro": records})
    estado = salida.get("estado")
    if estado == "vigente":
        return ("vigente", salida.get("buzon"), salida.get("sesion"))
    if estado == "relevada":
        return ("relevada", salida.get("buzon"), salida.get("vigente"))
    return ("ajena", None, None)


def buzon_propio(root: str, titulo: str | None = None, sesion: str | None = None,
                 db_path: str | None = None) -> str | None:
    """Buzón propio: AGENT_RELAY_BUZON o el título exacto; con identidad conocida
    el candidato debe estar entre destinatarios/firmantes, sin ella la última
    lectura y luego el título."""
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env:
        return env
    records = sesiones(root) if sesion else None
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
            return None if records is not None and roles.es_buzon_gestionado(cand) else cand
        if con_identidad:
            return None
    titulo = (titulo or "").strip()
    if records is not None and roles.es_buzon_gestionado(plain(titulo)):
        return None
    return titulo if titulo in mailboxes(root) else None


def identidad(cwd: str, sesion: str | None = None) -> tuple[str, str | None]:
    """(carpeta de buzones, buzón propio) de una sesión que vive en `cwd`.

    IDENTIDAD-POR-REGISTRO: el único punto que lo resuelve (`relay quien`, el
    hook y el plugin lo usan). Sin gestión es un ValueError, nunca una ruta inventada.
    """
    r = subprocess.run(["git", "rev-parse", "--show-toplevel"], cwd=cwd,
                       capture_output=True, text=True)
    top = r.stdout.strip()
    if r.returncode != 0 or not top or gestion is None:
        raise ValueError(f"{cwd} no está en un repositorio con gestión")
    root = os.path.abspath(gestion.inbox_root(top))
    if not os.path.isdir(root):
        raise ValueError(f"no existe la carpeta de buzones {root}")
    return root, buzon_propio(root, sesion=sesion)


# --- Autorización tipada (RUST-31): mudado desde `messaging.authorization`
# (borrado). La validación y el destino los decide `relay notice`; el envío
# y el barrido siguen aquí, junto al buzón.
def _pedir_destino(root: str, tipo: str, reemplazos=()) -> str | None:
    """Buzón que tiene `autoriza:<tipo>`, o None (fail-closed → al-dueño)."""
    salida = _notice({"op": "autorizacion.destino", "tipo": tipo,
                      "reemplazos": list(reemplazos),
                      "buzones": roles.roles_con_autoriza(f"autoriza:{tipo}", root)})
    return salida.get("destino")


def pedir(root: str, tipo: str, ticket: str | None, motivo: str,
          sender: str, head: str | None = None, reemplazos=()) -> str | None:
    """Valida, resuelve el destino y envía una autorización por `ruteo.enviar`."""
    salida = _notice({"op": "autorizacion.validar", "tipo": tipo,
                      "ticket": ticket, "motivo": motivo})
    if "denegado" in salida:
        raise ValueError(salida["denegado"])
    tipo, ticket, motivo = salida["tipo"], salida["ticket"], salida["motivo"]
    if tipo == "files":
        rutas = _notice({"op": "autorizacion.rutas", "motivo": motivo})["rutas"]
        motivo = f"{motivo} · rutas: {'; '.join(rutas)}"
    fija = (f"autorizacion tipo={tipo} ticket={ticket} head={head or '-'} "
            f"PM={sender} motivo={motivo}")
    dest = _pedir_destino(root, tipo, reemplazos)
    if dest is None:
        texto = f"[al-dueño] {fija}"
        if tipo == "candados-ok" and not reemplazos:
            texto += " (sin reemplazo por assert borrado)"
        if tipo == "tope":
            texto += (" (pide mover la lógica a un módulo nuevo o agregar el archivo "
                      "nuevo a Files; no se sube el tope de frontera.txt)")
        return ruteo.enviar(root, "al-dueno", sender, texto, ticket=ticket)
    return ruteo.enviar(root, "autorizacion", sender, f"[encargo] {fija}",
                        ticket=ticket, pm=dest)
from messaging.store import (  # noqa: E402
    abrir_estado, crear_dir_estado, mover_estado, borrar_estado)
from messaging.opportunities import (  # noqa: E402
    OPO_TERMINAL, _linea_activa, linea_activa, _lineas_abiertas, _pms_libres, _minutos,
    edad_fila, _linea_en_main, _orden_drop, _visto_tecnico,
    _previo_vigilancia, _oportunidades, corte_arranque,
    corte_arranque as _corte_arranque, _desde_corte,
    _posterior, _fecha_estricta, _CACHE_DECISIONES,
    decisiones_pendientes, decisiones_pendientes as _decisiones_pendientes)
from messaging.watch import (  # noqa: E402
    ESTADO_CHECK, TICKET_RE, _dev_buzon_vivo, _lineas_wakes,
    _sesion_registrada, _ultima_actividad, _conteo_wakes, _tope_reenvios,
    resumen_wake, aviso_wake, _despertar_falla, _min_desde,
    _diagnostico_buzon, _sin_barrido, _filas_status,
    _empieza, _cargar_estado, _guardar_estado, _vigilancia, _devs_corriendo,
    _enjambre, _cupo_ocioso, devs_corriendo)
from board.launchable import (_archivos_ticket, _deps_fila, _entregas_abiertas,
                       _lanzables_y_oportunidades_datos, _linea_ticket,
                       exigir_sesion_pm, lanzables)  # noqa: E402
from worktree.freeze import exigir_descongelado  # noqa: E402
from messaging.store import launch_lock_unico as launch_lock  # noqa: E402,E501
from worktree.lines import quieto_en_linea  # noqa: E402

# M-2381: `inbox` es la fachada; los llamadores ajenos usan este puerto público
# en vez de tocar el privado `_oportunidades` (y `_decisiones_pendientes`, ya
# público en el import de arriba). Reenvía: sin lógica ni conducta nueva.
def oportunidades(root: str, gestion: str, today: datetime.datetime, db, estado: dict,
                  filas: list, previo: dict, lanz: list[dict] | None = None,
                  cupo: tuple[str, str] = ("", "")) -> tuple[list[str], list[str]]:
    """Puerto público de `_oportunidades` para tests y lectores ajenos."""
    return _oportunidades(root, gestion, today, db, estado, filas, previo, lanz, cupo)

# M-2354: `inbox` es la fachada; los lectores ajenos usan este puerto público.
def filas_status(gestion: str, lector=None) -> list[tuple[str, str, list[str]]]:
    """Filas del tablero ya derivadas, sin exponer el nombre privado."""
    return _filas_status(gestion, lector)


def diagnostico(root: str, today: datetime.datetime | None = None,
                db_path: str | None = None) -> tuple[list[str], list[str]]:
    """Diagnóstico EJEC-DP para `check`: buzon, vigilancia, enjambre y opportunities.
    Escala pendientes y [al-dueño] al asistente (`al_dueno.escala`/`alarma`); el
    corte de la primera corrida evita escalar lo previo. Retorna (lineas, flags)."""
    today = today or datetime.datetime.now().astimezone()
    lineas: list[str] = []
    flags: list[str] = []
    db = None  # el diagnóstico ya no abre bases: `db_path` queda por compatibilidad
    try:
        estado = _cargar_estado(root)
        corte = _corte_arranque(estado, today)
        wakes = _lineas_wakes(root)  # semántica legacy: cuenta todas las wakes
        memo = {}; pendientes, _ = resuelto.revisar(root, _decisiones_pendientes(root, corte), memo=memo)  # AVISO-OBSOLETO-SE-CIERRA (R2)
        for pm in mailboxes(root):
            noleidos = [m for m in messages(root, pm) if m.unread]
            linea, flag = _diagnostico_buzon(root, pm, noleidos, wakes,
                                             _sesion_registrada(root, pm), today,
                                             pendientes)
            lineas.append(linea)
            if flag:
                flags.append(flag)
        asis = al_dueno.asistente(root)
        le, fe = al_dueno.escala(root, pendientes, today, asis, memo=memo)
        lineas.extend(le)
        flags.extend(fe)
        la, fa = al_dueno.alarma(root, corte, today, asis, memo=memo)
        lineas.extend(la)
        flags.extend(fa)
        gestion = _gestion_de(root)
        if not gestion:
            lineas.append("vigilancia: sin STATUS junto al buzón, solo buzón")
            _guardar_estado(root, estado)  # R5 fix 1: persiste el corte aunque no haya STATUS
            return lineas, flags
        if reposo.pasada_muda(estado, today):  # primera pasada tras despertar: muda
            _guardar_estado(root, estado); return lineas, flags
        filas = _filas_status(gestion)
        previo = _previo_vigilancia(estado)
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
        lineas.extend(_sin_barrido(root, gestion))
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
    with contextlib.suppress(Exception):  # DESPERTAR-PENDIENTE: best-effort, nunca rompe el check
        import wakeup.wake as despertar
        despertar.retomar_pendientes(root)
    for pm in mailboxes(root):
        seen = set()
        vivos = messages(root, pm)
        entregados = _conteo_wakes(root, pm, [m.id for m in vivos], lineas=_lineas_wakes(root))
        for m in vivos:
            if m.id in seen:
                flags.append(f"{pm}: {m.id} repeats")
            seen.add(m.id)
            if not m.unread:
                continue
            age = age_hours(m.sent, today)
            if age is None:
                flags.append(f"{pm}: {m.id} has an unreadable date {m.sent!r}")
            elif age > max_hours:
                estado = "entregado sin ack hace" if entregados[m.id] else "unread for"
                flags.append(f"{pm}: {m.id} from {m.sender} {estado} {age:.0f} h")
    flags.extend(unregistered.sin_registro(root, today))
    flags.extend(alarma_servicio())
    return flags


def _kick(root: str) -> None:
    """EJEC-P3: dispara el barrido desde check/lanzar, sin Programador de tareas (D-15)."""
    if not any(e.get("project") for e in launch_records(root)):
        return  # sin repo conocido, nada que barrer
    # El barrido es del núcleo: no depende de qué harness esté usando el buzón.
    # Arranca por nombre de comando, igual antes y después del retiro del puente.
    subprocess.Popen(argv_relay_puente("barrido", "--kick", root),
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL, start_new_session=(os.name == "posix"))


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("send", help="write a message to another PM's mailbox")
    s.add_argument("root")
    s.add_argument("--to", required=False)
    s.add_argument("--from", dest="sender", required=True)
    s.add_argument("text", nargs="?")
    s.add_argument("--msg", default=None,
                   help="alias del texto posicional (error si viene con texto o sin texto)")
    s.add_argument("--pide", default=None, help="tipo de autorización; resuelve el destino")
    s.add_argument("--ticket", default=None)
    s.add_argument("--head", default=None)
    s.add_argument("--reemplazo", action="append", default=[])
    r = sub.add_parser("read", help="print a PM's unread messages")
    r.add_argument("root")
    r.add_argument("pm")
    r.add_argument("--todos", action="store_true",
                   help="imprime también las leídas del archivo vivo (no el archivado)")
    a = sub.add_parser("ack", help="mark messages read, after acting on them")
    a.add_argument("root")
    a.add_argument("pm")
    a.add_argument("ids", nargs="+")
    a.add_argument("--sesion", default=None, help="id de sesión: identidad contra .pm-sessions.json")
    p = sub.add_parser("pending", help="la línea del buzón propio con no leídos, o nada")
    p.add_argument("root")
    p.add_argument("--titulo", "--buzon", dest="titulo", default=None,
                   help="título de la sesión (el buzón solo si lo nombra exacto)")
    p.add_argument("--sesion", default=None,
                   help="id de sesión (el último buzón que esa sesión leyó)")
    rl = sub.add_parser("relevada", help="si una sesión PM/PO fue reemplazada: vigente, relevada o ajena")
    rl.add_argument("root")
    rl.add_argument("--sesion", required=True, help="id de sesión a evaluar")
    rl.add_argument("--db", default=None, help="base del harness (por defecto, la del servicio)")
    c = sub.add_parser("check", help="flag messages unread for too long")
    c.add_argument("root")
    c.add_argument("--max-hours", type=float, default=4)
    c.add_argument("--sin-barrido", action="store_true",
                   help="no dispara el barrido (lo usa `barrido.py`)")
    h = sub.add_parser("hook", help="for a harness hook: prints `pending`, never fails")
    h.add_argument("root", nargs="?", default=None,
                   help="carpeta de buzones; sin ella se resuelve desde el cwd")
    g = sub.add_parser("registrar", help="da de alta la sesion de este buzon en su harness")
    g.add_argument("root")
    g.add_argument("buzon")
    g.add_argument("--harness", required=True,
                   help="nombre del adapter; el harness del servicio usa su alta propia --pm")
    g.add_argument("--sesion", required=True, help="id de sesion en ese harness")
    lz = sub.add_parser("lanzar", help="encola un dev para el lanzador del servicio")
    lz.add_argument("root")
    lz.add_argument("--pm", required=True, help="PM dueño, ej. PM-ui")
    lz.add_argument("--ticket", required=True, help="id del ticket, ej. CAL-25")
    lz.add_argument("--prompt", required=True, help="ruta al prompt del dev")
    lz.add_argument("--from", dest="sender", default=None, help="quien pide el lanzamiento (por defecto, el PM)")
    lz.add_argument("--repo", dest="project", help="repositorio de aplicación (por defecto, repo del directorio actual)")
    lz.add_argument("--linea", help="rama pm/<línea>; por defecto, la línea abierta del PM (se abre si no tiene)")
    lz.add_argument("--harness", help="nombre del adapter; por defecto, el del servicio")
    lz.add_argument("--retry", action="store_true", help="devolución explícita del PM tras revisar una entrega; no salta pedidos activos o inciertos")
    args = ap.parse_args(argv)

    try:
        if args.cmd not in ("lanzar", "hook"):  # lanzar has its own check; a hook never fails
            args.root = mailbox_arg(args.root, create=args.cmd == "send")
        if args.cmd == "lanzar":
            print(lanzar(args.root, args.pm, args.ticket, args.prompt, args.sender, retry=args.retry, project=args.project, linea=args.linea, harness=args.harness))
            proyectos.suelto("lanzar", args.root)  # FONDO-A-EVENTOS: el tick corre ya
            return 0
        elif args.cmd == "send":
            if (args.msg is None) == (args.text is None):
                raise ValueError("send necesita el texto posicional o --msg, no ambos ni ninguno")
            if args.pide:
                print(pedir(args.root, args.pide, args.ticket,
                            args.msg if args.msg is not None else args.text,
                            args.sender, args.head, args.reemplazo))
                return 0
            if not args.to:
                raise ValueError("send necesita --to (o --pide)")
            destino_valido.validar_cli(args.root, args.to)
            print(send(args.root, args.to, args.sender,
                       args.msg if args.msg is not None else args.text))
        elif args.cmd == "read":
            print(read(args.root, args.pm, todos=args.todos))
        elif args.cmd == "ack":
            missing = ack_propio(args.root, args.pm, args.ids, sesion=args.sesion)
            if missing:
                print(f"not found: {' '.join(missing)}", file=sys.stderr)
                return 2
            print("ok")
        elif args.cmd == "check":
            reposo_macos.instalar()  # RELOJ-SIN-REPOSO R3: fuente de reposo desde el arranque del check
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
            out = pending(args.root, buzon_propio(args.root, titulo=args.titulo, sesion=args.sesion),
                          sesion=args.sesion)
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
            import wakeup.wake as despertar
            entry = despertar.registrar_sesion(args.root, args.buzon, args.harness, args.sesion)
            print(f"{plain(args.buzon)}: {entry['harness']} {entry['id']}")
        else:
            try:
                evento = json.load(sys.stdin)
            except ValueError:
                evento = None
            try:
                sid = evento.get("session_id") if isinstance(evento, dict) else None
                sid = sid if isinstance(sid, str) else None
                if args.root is None:  # IDENTIDAD-POR-REGISTRO: misma primitiva que `relay quien`
                    root, buzon = identidad(os.getcwd(), sid)
                    out = pending(root, buzon, sesion=sid) if buzon else ""
                else:
                    buzon = buzon_propio(args.root)  # hook del harness: solo la variable de entorno
                    out = pending(mailbox_arg(args.root), buzon, sesion=sid) if buzon else ""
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
