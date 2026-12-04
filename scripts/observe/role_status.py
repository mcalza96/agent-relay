#!/usr/bin/env python3
"""ESTADO-POR-ROL: firmas, decisiones y salud en una pantalla, sin mensajes.

`relay estado <gestión> --rol <rol>` solo lee. La firma pendiente se calcula en
`pendientes.firmas_pendientes` (la misma que usa el aviso); aquí solo se filtra
por la política del rol y se formatea. No importa adapters y no escribe nada.
"""
from __future__ import annotations

import argparse
import datetime
import glob
import json
import os
import re
import sys

import messaging.state_notices as estado_avisos
import messaging.mailbox as inbox
import board.launchable as lanzables
import board.pending as pendientes
import core.thresholds as umbrales
import wakeup.wake_loop as wake_nucleo
from worktree import approvals as aprobaciones

TOPE_LINEAS = 40
ROLES = ("po", "tecnica", "pm")
_RUTA_ABS = re.compile(r"(?<![\w])/(?:Users|private|tmp|var|home)/[^\s,;:)\"']+")


def _resolver(path: str) -> tuple[str, str] | None:
    """(inbox, gestión) desde la ruta dada; None si la gestión no resuelve."""
    dado = os.path.abspath(path)
    if os.path.isdir(dado) and glob.glob(os.path.join(dado, "epic-*", "STATUS.md")):
        gestion, root = dado, os.path.join(dado, "inbox")
    else:
        root, gestion = dado, inbox._gestion_de(dado)
    if not gestion or not os.path.isdir(gestion):
        return None
    return root, gestion


def _pasada_fondo(gestion: str, today: datetime.datetime) -> str:
    """Última pasada del fondo en `costo-fondo.jsonl`, sin reescribirla."""
    ruta = os.path.join(gestion, ".sesiones", "costo-fondo.jsonl")
    try:
        with open(ruta, encoding="utf-8") as archivo:
            filas = [json.loads(linea) for linea in archivo.read().splitlines() if linea.strip()]
    except (OSError, UnicodeError, ValueError):
        return "sin pasada"
    inicios = [float(f["inicio_s"]) for f in filas
               if isinstance(f, dict) and f.get("tarea") == "sweep"
               and isinstance(f.get("inicio_s"), (int, float))]
    if not inicios:
        return "sin pasada"
    minutos = max(0.0, (today.timestamp() - max(inicios)) / umbrales.SEG_POR_MIN)
    return f"hace {minutos:.0f} min"


def linea_salud(root: str, gestion: str, today: datetime.datetime | None = None) -> str:
    """Una línea de salud: gates, última pasada del fondo, cupo y lanzables.

    Pública: el despertar por firma la usará como encabezado (ESTADO-NO-ES-MENSAJE).
    """
    today = today or datetime.datetime.now().astimezone()
    cola = pendientes._cola_gates(gestion, today)[0]
    espera, corriendo = "?", "?"
    m = re.search(r"(\d+) en espera, (\d+) corriendo", cola)
    if m:
        espera, corriendo = m.group(1), m.group(2)
    try:
        vivos = wake_nucleo.vivos_en(root)[0]
    except Exception:
        vivos = 0
    lanz = lanzables.lanzables(gestion) if gestion else []
    listos = sum(1 for fila in lanz if fila.get("motivo") is None)
    return (f"salud: gates {corriendo} corriendo {espera} en espera; "
            f"fondo {_pasada_fondo(gestion, today)}; "
            f"cupo {vivos}/{umbrales.cupo_maquina}; lanzables {listos}")


def _exige_rol(root: str, datos: dict, rol: str) -> bool:
    """¿La política del PR exige este rol? (`politica` + `_ui_de_pr`)."""
    pr, project = datos.get("pr"), datos.get("project") or ""
    try:
        ui = aprobaciones._ui_de_pr(root, pr) is not False
    except Exception:
        ui = True
    try:
        requeridas = aprobaciones.politica(project, ui=ui)
    except (ValueError, TypeError, OSError):
        requeridas = ["po"] if ui else ["tecnica"]  # defaults documentados de `politica`
    return rol in requeridas


def _ya_firmo(gestion: str, project: str, pr, head: str, rol: str) -> bool:
    """Firma de este rol sobre este head exacto (una sola lectura del registro)."""
    try:
        from core.config import raiz_gestion
        base = raiz_gestion(project) if project else gestion
    except Exception:
        base = gestion
    ruta = os.path.join(base, ".sesiones", "aprobaciones.jsonl")
    try:
        with open(ruta, encoding="utf-8") as archivo:
            lineas = archivo.read().splitlines()
    except (OSError, UnicodeError):
        return False
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if (isinstance(fila, dict) and fila.get("pr") == pr
                and fila.get("sha") == head and fila.get("por") == rol):
            return True
    return False


def lineas_firmas(root: str, gestion: str, rol: str,
                  today: datetime.datetime | None = None) -> list[str]:
    """Firmas que la política exige al rol y que aún no firmó sobre el head."""
    today = today or datetime.datetime.now().astimezone()
    from sweep.sweep import _gate_resumen  # import diferido: solo lectura de gates.jsonl
    salida: list[str] = []
    for firma in pendientes.firmas_pendientes(root, today):
        if firma["mergeada"]:
            continue
        datos = firma["datos"]
        if not _exige_rol(root, datos, rol):
            continue
        pr, project = datos.get("pr"), datos.get("project") or ""
        head = datos.get("pr_head") or datos.get("head") or datos.get("commit") or ""
        if _ya_firmo(gestion, project, pr, head, rol):
            continue
        ticket = datos.get("ticket") or firma["ticket"] or firma["pid"]
        salida.append(f"firma: PR #{pr} {head[:12]} {ticket} "
                      f"{_gate_resumen(project, pr, head)} {firma['minutos']:.0f} min")
    return salida


def lineas_decisiones(root: str, today: datetime.datetime | None = None) -> list[str]:
    """Autorizaciones y decisiones sin respuesta, con su M-NNN."""
    today = today or datetime.datetime.now().astimezone()
    corte = pendientes._corte(inbox._cargar_estado(root), today)
    salida = []
    for pm, mensaje in inbox._decisiones_pendientes(root, corte):
        minutos = inbox._minutos(mensaje.sent, today)
        cuando = f"{minutos:.0f} min" if minutos is not None else "?"
        texto = (mensaje.text or "").strip().splitlines()
        salida.append(f"decision: {pm} {mensaje.id} {cuando}: {texto[0] if texto else '(sin texto)'}")
    return salida


def lineas_autorizaciones(root: str, gestion: str, rol: str,
                          today: datetime.datetime | None = None) -> list[str]:
    """Autorizaciones abiertas con su M-NNN; se van al responder con la cita."""
    from core import rust_puente
    from core import roles as roles_mod
    today = today or datetime.datetime.now().astimezone()
    todas = [(buzon, mensaje) for buzon in inbox.mailboxes(root)
             for mensaje in inbox.messages(root, buzon)]
    salida = []
    for buzon, mensaje in todas:
        marca = rust_puente.llamar(
            "notice", {"op": "autorizacion.parse", "texto": mensaje.text or ""}).get("marca")
        if not marca:
            continue
        autorizados = set(roles_mod.roles_con_autoriza(f"autoriza:{marca['tipo']}", gestion or root))
        citado = re.compile(r"\b" + re.escape(mensaje.id) + r"\b")
        respondida = any(
            not (otro_buzon == buzon and otro.id == mensaje.id)
            and otro.sender in autorizados and citado.search(otro.text or "")
            for otro_buzon, otro in todas)
        if respondida:
            continue
        minutos = inbox._minutos(mensaje.sent, today)
        cuando = f"{minutos:.0f} min" if minutos is not None else "?"
        salida.append(f"autorizacion: {marca['tipo']} {mensaje.id} {cuando} "
                      f"ticket={marca['ticket']} head={marca['head']} "
                      f"PM={marca['pm']} en {buzon}")
    return salida


def _sin_rutas(lineas: list[str], root: str, gestion: str) -> list[str]:
    """Ninguna ruta absoluta en la salida (ni la gestión, ni el repo)."""
    conocidas = sorted({p for p in (root, gestion) if p}, key=len, reverse=True)
    salida = []
    for linea in lineas:
        for ruta in conocidas:
            linea = linea.replace(ruta, "<ruta>")
        salida.append(_RUTA_ABS.sub("<ruta>", linea))
    return salida


def _recorta(lineas: list[str]) -> list[str]:
    if len(lineas) <= TOPE_LINEAS:
        return lineas
    faltan = len(lineas) - (TOPE_LINEAS - 1)
    return lineas[:TOPE_LINEAS - 1] + [f"... y {faltan} líneas más fuera del tope de {TOPE_LINEAS}"]


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("gestion", nargs="?", default=None,
                    help="carpeta de gestión (o su inbox); por defecto, el directorio actual")
    ap.add_argument("--rol", required=True, help="po, tecnica o pm (con --buzon)")
    ap.add_argument("--buzon", default=None, help="buzón del rol pm")
    args = ap.parse_args(argv)
    if args.rol not in ROLES:
        print(f"estado: rol sin vista definida ({args.rol}); usa po, tecnica o pm", file=sys.stderr)
        return 2
    if args.rol == "pm" and not args.buzon:
        print("estado: --rol pm necesita --buzon <PM>", file=sys.stderr)
        return 2
    resuelto = _resolver(args.gestion or os.getcwd())
    if resuelto is None:
        print("estado: sin gestión resoluble", file=sys.stderr)
        return 2
    root, gestion = resuelto
    today = datetime.datetime.now().astimezone()
    lineas = [linea_salud(root, gestion, today), ""]
    activos = estado_avisos.activos(root, today)
    if activos:
        lineas.append("Avisos de estado activos:")
        lineas.extend(estado_avisos.linea(fila, today) for fila in activos)
        lineas.append("")
    if args.rol == "pm":
        estado = inbox._cargar_estado(root)
        lineas.extend(pendientes._pm(root, gestion, args.buzon, today, estado))
    else:
        firmas = lineas_firmas(root, gestion, args.rol, today)
        decisiones = lineas_decisiones(root, today)
        lineas.append("Firmas pendientes:")
        lineas.extend(firmas or ["firmas: ninguna"])
        lineas.extend(["", "Autorizaciones y decisiones pendientes:"])
        lineas.extend(decisiones or ["decisiones: ninguna"])
        lineas.extend(["", "Autorizaciones pendientes:"])
        lineas.extend(lineas_autorizaciones(root, gestion, args.rol, today)
                      or ["autorizaciones: ninguna"])
    sys.stdout.write("\n".join(_recorta(_sin_rutas(lineas, root, gestion))) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
