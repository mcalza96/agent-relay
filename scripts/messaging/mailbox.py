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
from messaging import reposo_macos  # CORTE-CAPAS-CORE / RELOJ-SIN-REPOSO R3: adaptador del sistema fuera del núcleo
# RUST-30: `unregistered` se retira; `check` delega el escaneo de buzones en
# relay-notify (el aviso de gestión sin registro vuelve en RUST-32).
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
    _linea_mensaje, read, gestion_de as _gestion_de, estado as _estado)
from messaging.identity import (  # noqa: E402
    buzon_propio, identidad, _TITULO_PM, _titulo_sesion, relevo_estado,
    commands, plain, _PUERTOS, _puertos,
    sesiones_puerto, sesiones_puerto as _sesiones_puerto,
    turno_puerto, estado_puerto, estado_puerto as _estado_puerto, ms_de,
    texto_usuario, destinatario_de, firmantes_de,
    _READ, _buzon_por_sesion)
from messaging.launch_queue import (  # noqa: E402
    pending, age_hours, _infer_expected, write_request, devs_procesados,
    status_recibo, pedido_abierto, _review_pending, read_dev_prompt, lanzar)
# RUST-21B: el único escritor de la cola se reexporta aquí para que `board/`
# no abra una arista nueva de capa (la de mailbox → transition ya existe).
from worktree.transition import (  # noqa: E402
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
from worktree.transition import launch_lock_unico as launch_lock  # noqa: E402,E501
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
                import messaging.authorization as autorizacion
                print(autorizacion.pedir(args.root, args.pide, args.ticket,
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
