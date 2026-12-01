#!/usr/bin/env python3
"""Rotación del log del fondo por tamaño y mudanza única de los logs muertos.

`barrido.py` llama a `rotar_log_fondo` al inicio de la pasada. El código vive
aquí para no crecer el módulo del barrido, que tiene deuda R5 congelada.

launchd abre el archivo al lanzar, pero el fondo vive horas drenando el gate y
hereda su salida: rotar por rename dejaría al proceso vivo escribiendo en la
copia. Se copia a `.1` y se trunca el vivo (mismo inode), así un descriptor ya
abierto en modo append sigue cayendo en el vivo, nunca en `.1`.
"""
from __future__ import annotations

import os
import shutil

import core.projects as proyectos

LOG_FONDO = "relay-fondo.log"
TOPE_LOG_FONDO = 10 * 1024 * 1024
LOGS_MUERTOS = ("gate-worker.log", "post-merge.log", "agent-relay-sweep.log")
MARCA_LOGS_MUERTOS = ".logs-muertos-movidos"


def _raiz_logs(casa: str | None) -> str:
    return os.path.join(casa or os.path.expanduser("~"), "Library", "Logs")


def mover_logs_muertos(raices, *, marca_nombre=MARCA_LOGS_MUERTOS) -> list[str]:
    """Mueve una sola vez los logs sin escritor a `archivo/` junto a cada uno.

    La marca por raiz congela la mudanza: aunque un nombre reaparezca, no se
    rehace. Best-effort: un error de FS nunca tumba la pasada del fondo.
    """
    salidas = []
    for raiz in raices:
        raiz = str(raiz)
        marca = os.path.join(raiz, marca_nombre)
        if os.path.exists(marca):
            continue
        archivo = os.path.join(raiz, "archivo")
        movidos = []
        for nombre in LOGS_MUERTOS:
            origen = os.path.join(raiz, nombre)
            if not os.path.isfile(origen):
                continue
            try:
                os.makedirs(archivo, exist_ok=True)
                shutil.move(origen, os.path.join(archivo, nombre))
                movidos.append(nombre)
            except OSError:
                pass
        try:
            with open(marca, "w", encoding="utf-8") as f:
                f.write("\n".join(movidos) + "\n")
        except OSError:
            pass
        if movidos:
            salidas.append(f"logs muertos: {', '.join(movidos)} -> {archivo}")
    return salidas


def rotar_log_fondo(casa: str | None = None, *, raices_muertas=None) -> list[str]:
    """Copia el vivo a `.1` y lo trunca si supera el tope; mueve los muertos.

    Nunca rename: truncar in place conserva el inode, asi un descriptor ya
    abierto en modo append sigue escribiendo en el vivo, no en `.1`.
    """
    logs = _raiz_logs(casa)
    vivo = os.path.join(logs, LOG_FONDO)
    salidas = []
    try:
        if os.path.getsize(vivo) > TOPE_LOG_FONDO:
            shutil.copyfile(vivo, vivo + ".1")
            with open(vivo, "w", encoding="utf-8"):
                pass
            salidas.append(f"log-fondo: rotado a {LOG_FONDO}.1")
    except OSError:
        pass
    if raices_muertas is None:
        raices_muertas = [logs]
        try:
            raices_muertas += [os.path.join(g, ".sesiones")
                               for g in proyectos.gestiones(casa=casa)]
        except (Exception, SystemExit):
            pass
    salidas.extend(mover_logs_muertos(raices_muertas))
    return salidas
