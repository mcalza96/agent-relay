"""GATE-TRANSITORIO-REENCOLA: un fallo pasajero del gate se reencola hasta N veces.

Una sola clasificación «transitorio»: hijo sin veredicto o worker muerto a mitad
de corrida (estado `interrumpido`). Se reencola con `reintentos` bien contado;
agotado el tope queda terminal y el llamador avisa una vez. Sin reloj propio.
"""
from __future__ import annotations

import contextlib
import time

import umbrales

SIN_VEREDICTO = "sin veredicto"


def clasificar(estado: str, detalle: str = "") -> str:
    """`error` por hijo sin veredicto es transitorio: pasa a `interrumpido`."""
    return "interrumpido" if estado == "error" and SIN_VEREDICTO in (detalle or "") else estado


def reencolar(gestion: str, pedido: dict) -> dict:
    """Copia el pedido a la cola como `encolado` con `reintentos` + 1."""
    import gate_cola as gc
    with gc._bloqueo(gestion):
        pedidos = gc._leer(gestion)
        seq = max([p.get("seq", 0) for p in pedidos] + [0]) + 1
        nuevo = {k: v for k, v in pedido.items()
                 if k not in ("id", "seq", "estado", "inicio_ts", "inicio", "dueno", "drenador",
                              "fin", "espera_s", "avisado_tope", "motivo", "detalle")}
        nuevo.update(id=f"G-{seq}", seq=seq, estado="encolado", encolado_ts=time.time(),
                     encolado=gc._ahora_iso(), reintentos=pedido.get("reintentos", 0) + 1,
                     reencolado_de=pedido.get("id"), reencolado=True)
        pedidos.append(nuevo)
        gc._escribir(gestion, pedidos)
        return dict(nuevo)


def reintentar(gestion: str, pedido: dict) -> dict | None:
    """Pedido `interrumpido` con reintentos por gastar: lo reencola y lo devuelve.
    None si no es transitorio o se agotó el tope (el llamador avisa)."""
    if pedido.get("estado") != "interrumpido":
        return None
    if pedido.get("reintentos", 0) >= umbrales.gate_reintentos_max:
        return None
    return reencolar(gestion, pedido)


def recoger(gestion: str) -> None:
    """`check`: corriendo con dueño y drenador muertos se reencola y se despierta al drenador."""
    import gate_cola as gc
    from drenaje_fondo import despertar
    with contextlib.suppress(Exception):
        if any(x[1] == "encolado" for x in gc.reclamar_huerfanos(gestion)):
            despertar(gestion)
