"""MOTOR-RESUME: un pedido lanzado sin commit y sin dev declara qué espera.

ORDEN después de reconcile. Actúa sobre recibos `lanzado` sin commit, con la
sesión muerta y más de `detenido_min` desde el lanzamiento: escribe una espera
`{regla: resume, tipo, de, desde, commit: None}`. Sin dependencia abierta,
avisa una vez al PM con las dos salidas (relanzar con `--retry` o descartar).
Al cerrarse la dependencia esperada, manda un solo [encargo] de retorno y
retira la espera; una pasada posterior no repite el aviso.

No importa `board`: `entry["de"]` trae las dependencias abiertas ya resueltas
por `lanzables.dependencias_abiertas` (quien llama al motor las pasa). Sin
reloj ni literales de tiempo propios: el tope sale de `umbrales`, la hora del
motor. Sin sleep ni procesos.
"""
from __future__ import annotations

import time

import core.pid as _pid
import messaging.routing as ruteo
import core.thresholds as umbrales
from core import turn
from core.records import epoch
from messaging.store import proyectar_recibo

ORDEN = 30
REGLA = "resume"


def _deps(entry: dict) -> list[str]:
    """Dependencias abiertas ya resueltas en el entry (cadena o lista)."""
    valor = entry.get("de", entry.get("dependencias_abiertas"))
    if isinstance(valor, str):
        return [valor] if valor else []
    if isinstance(valor, (list, tuple, set)):
        return [d for d in sorted(valor) if isinstance(d, str) and d]
    return []


def _detenido(entry: dict, data: dict, ahora: float) -> bool:
    """¿Detenido: lanzado, sin commit, sin dev vivo y pasado el tope?"""
    if (data.get("status") != "lanzado" or data.get("commit")
            or data.get("resume_enviado")):
        return False
    if _pid.pid_vivo(data.get("session")):
        return False
    inicio = epoch(data.get("created") or data.get("lanzado_ts")
                   or entry.get("ts") or data.get("ts"))
    if inicio is None or ahora <= inicio:
        return False
    tope = float(umbrales.leer(entry.get("project") or data.get("project")).get(
        "detenido_min", umbrales.POR_DEFECTO["detenido_min"]))
    return (ahora - inicio) > tope * umbrales.SEG_POR_MIN


def _salidas(root: str, entry: dict, pid: str, ticket: str, motivo: str) -> str:
    """Las dos salidas que el PM decide, citadas con el mismo formato del motor."""
    relanzar = turn.cita("inbox", "lanzar", root, "--pm", str(entry.get("pm") or ""),
                         "--ticket", ticket, "--retry")
    descartar = turn.cita("dev_worktree", "descartar", root, "--pedido", pid,
                          "--motivo", motivo)
    return f"relanza con {relanzar} o descarta con {descartar}"


def aplica(root: str, entry: dict, data: dict) -> bool:
    espera = data.get("espera") or {}
    if espera.get("regla") == REGLA:
        # Solo despierta cuando la dependencia esperada ya no está abierta.
        return (espera.get("tipo") == "ticket" and bool(espera.get("de"))
                and espera["de"] not in _deps(entry))
    return _detenido(entry, data, time.time())


def avanzar(root: str, entry: dict, data: dict) -> None:
    pid = data["id"]
    ticket = entry.get("ticket") or data.get("ticket") or pid
    pm = entry.get("pm") or data.get("pm")
    ahora = time.time()
    espera = data.get("espera") or {}

    if espera.get("regla") == REGLA:
        de = espera["de"]
        proyectar_recibo(root, pid, None, _quitar=("espera",), resume_enviado=de)
        data.pop("espera", None)
        data["resume_enviado"] = de
        texto = (f"[encargo] {ticket}: {pid} esperaba {de} (cerrado); "
                 f"{_salidas(root, entry, pid, ticket, f'dependencia {de} resuelta')}")
        ruteo.enviar(root, "tecnico", REGLA, texto, pm=pm, ticket=ticket,
                     hecho="resume:retomar", objeto=pid, head=de)
        return

    deps = _deps(entry)
    de = deps[0] if deps else None
    tipo = "ticket" if de else "sin-causa"
    proyectar_recibo(root, pid, None, espera={"regla": REGLA, "tipo": tipo, "de": de,
                                          "desde": ahora, "commit": None})
    if tipo == "sin-causa":
        motivo = "pedido detenido sin commit ni dependencia abierta"
        texto = (f"[encargo] {ticket}: {pid} {motivo}; "
                 f"{_salidas(root, entry, pid, ticket, motivo)}")
        ruteo.enviar(root, "tecnico", REGLA, texto, pm=pm, ticket=ticket,
                     hecho="resume:sin-causa", objeto=pid, head=ticket)
