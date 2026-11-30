"""CORTE-CAPAS-MAILBOX: lecturas del sistema que el buzón necesita sin subir de capa.

Tres primitivas que antes vivían en sweep/ y wakeup/ y que el buzón consultaba
desde la capa 1. La definición baja aquí (capa 0) y los módulos de arriba
reexportan: una sola copia, sin cambio de comportamiento.
"""
from __future__ import annotations

import os
import subprocess

import proyectos


def items_nuevos(vistos: dict, buzon: str, claves: list[str]) -> list[str]:
    """De `claves`, solo las que no estaban en el aviso anterior a `buzón`.

    El dedup pasa a ser por ítem: se guarda la lista actual, no una firma de la
    lista, así un ítem nuevo se nombra sin arrastrar los fijos. Si un ítem
    desaparece, deja de contar como avisado (igual que el dedup de lista).
    """
    actuales = list(dict.fromkeys(claves))
    anteriores = set(vistos.get(buzon) or ())
    nuevos = [c for c in actuales if c not in anteriores]
    vistos[buzon] = actuales
    return nuevos


ESTADO_SERVICIO = "servicio_obsoleto"


def alarma_servicio(casa=None):
    """Flag de `check`: obsoleto con devs vivos nunca se reinicia solo."""
    datos = proyectos._leer_estado(casa)
    return [f"servicio {n} obsoleto (pid {f.get('pid')}) con {f.get('vivos')} devs vivos: "
            "sin reinicio, se reintenta en la próxima pasada"
            for n, f in sorted((datos.get(ESTADO_SERVICIO) or {}).items())]


def _tabla_cwd() -> dict[int, str]:
    """{pid: cwd} de todos los procesos, en una sola llamada de solo lectura."""
    try:
        r = subprocess.run(["lsof", "-a", "-d", "cwd"],
                           capture_output=True, text=True)
    except Exception:
        return {}
    if r.returncode:
        return {}
    tabla: dict[int, str] = {}
    for ln in (r.stdout or "").splitlines():
        partes = ln.split(None, 8)
        if len(partes) != 9 or partes[0] == "COMMAND" or partes[3] != "cwd":
            continue
        try:
            tabla[int(partes[1])] = os.path.realpath(partes[8])
        except ValueError:
            continue
    return tabla


def _en_worktree(vistos: dict[int, str], top: str) -> list[int]:
    """Pids de la tabla con cwd dentro de `top` (ya con realpath)."""
    return sorted(p for p, c in vistos.items()
                  if c == top or c.startswith(top + os.sep))


def procesos_en_worktree(directorio: str, tabla=None) -> list[int]:
    """Pids con cwd dentro de `directorio`; nunca fuera de él.

    `tabla` ({pid: cwd}) es el doble de los tests; por defecto se lee del
    sistema. Solo lectura: no mata nada.
    """
    top = os.path.realpath(directorio)
    if tabla is None:
        vistos = _tabla_cwd()
    else:
        try:
            vistos = {int(p): os.path.realpath(c) for p, c in dict(tabla).items()}
        except Exception:
            return []
    return _en_worktree(vistos, top)
