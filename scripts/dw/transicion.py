#!/usr/bin/env python3
"""Único punto que escribe las transiciones de un pedido (recibo `.delivery`).

Un `transicionar` toma `launch_lock` UNA vez, relee el recibo, valida `de → a`
contra `TABLA`, aplica los datos y suelta el candado. Todo lo largo (gate, push,
`gh`, retiro de worktrees) corre afuera, así que el candado nunca se anida y
ningún otro módulo escribe recibos ni asigna `status`.

`integrado` y `registrado` del ticket son fases del recibo `delivered`: las
marcan `linea_integrada` y `pr` (ESTADO-PEDIDO deriva la fila del tablero desde
ahí). Ponerlos en `status` cambiaría lo que leen los comandos actuales, así que
la tabla usa los valores que el recibo realmente lleva.

Candados en `scripts/tests/test_transicion_unica.py`.
"""
from __future__ import annotations

import contextlib
import fcntl
import json
import os
import threading

from .nucleo import receipt

_lock_hilo = threading.local()


@contextlib.contextmanager
def launch_lock_unico(root: str):
    """El candado de lanzamientos; falla al instante si el hilo ya lo tiene.

    `flock` no es reentrante: tomarlo dos veces en el mismo hilo colgaba al
    proceso (INTEGRAR-SIN-AUTOBLOQUEO). Otros procesos siguen esperando.
    """
    if getattr(_lock_hilo, "activo", False):
        raise ValueError("launch_lock ya tomado en este hilo: no es anidable")
    from lanzar import _candado_path  # único punto que arma la ruta de la cola
    os.makedirs(os.path.dirname(_candado_path(root)), exist_ok=True)
    with open(_candado_path(root), "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        _lock_hilo.activo = True
        try:
            yield
        finally:
            _lock_hilo.activo = False


# de -> {a: condición}. `None` es la entrega inicial (todavía sin recibo).
# `None` como `a` significa "solo datos" (pr, preview, reubicación, integra en
# línea): no cambia el estado pero también pasa por el único escritor.
TABLA = {
    None: {"delivered": None, "descartado": None, "closed": "sin_merge"},
    "delivered": {"delivered": None, "verified": None, "superseded": None,
                  "descartado": None, "closed": "sin_merge"},
    "verified": {"verified": None, "closed": "retiro", "descartado": None},
    "superseded": {"descartado": None, "closed": "sin_merge"},
    "closed": {},
    "descartado": {},
}

_TERMINALES = ("closed", "descartado")


def _validar(de: str | None, a: str | None, vigente: dict, datos: dict) -> None:
    if "status" in datos:
        raise ValueError("transicionar: el estado se pasa en `a`, no en los datos")
    if a is None:
        if de is None:
            raise ValueError("falta una entrega con commit")
        if de not in TABLA or de in _TERMINALES:
            raise ValueError(f"el recibo está en «{de}»: solo se actualizan recibos abiertos")
        return
    condicion = TABLA.get(de, {}).get(a, False)
    if condicion is False:
        de_texto = de or "lanzado"
        raise ValueError(f"transición {de_texto} → {a} no permitida")
    if condicion == "retiro" and not vigente.get("verified"):
        raise ValueError("pasar a closed sin retiro verificado no está permitido")
    if condicion == "sin_merge" and datos.get("sin_merge") is not True:
        raise ValueError("pasar a closed sin retiro verificado no está permitido")


def transicionar(root: str, id: str, a: str | None = None, **datos):
    """Escribe el recibo bajo `launch_lock`; devuelve el recibo ya vigente.

    `_esperado` (opcional) es la foto leída antes del trabajo largo: si el
    recibo cambió mientras tanto, se rechaza sin escribir. `_cambio` sustituye
    el mensaje de ese rechazo. `_quitar` enumera claves a retirar y `_path`
    permite pasar la ruta ya resuelta por el comando (dobles de tests).
    """
    import inbox  # perezoso: inbox importa dw.lineas

    esperado = datos.pop("_esperado", None)
    cambio = datos.pop("_cambio", "el recibo cambió durante la transición; reintenta")
    quitar = datos.pop("_quitar", ())
    path = datos.pop("_path", None) or receipt(root, id)
    with inbox.launch_lock(root):
        vigente = json.loads(path.read_text()) if path.exists() else {}
        if esperado is not None and vigente != esperado:
            raise ValueError(cambio)
        vigente.setdefault("id", id)
        _validar(vigente.get("status"), a, vigente, datos)
        if a is not None:
            vigente["status"] = a
        for clave in quitar:
            vigente.pop(clave, None)
        vigente.update(datos)
        inbox.write_request(str(path), vigente)
    try:  # MOTOR-AVANZAR: fuera del candado; un fallo del aviso no rompe la transición
        import motor  # perezoso: motor importa este módulo
        motor.despertar(root, vigente.get("project"))
    except Exception:
        pass
    return vigente


def escribir_estado(path, datos: dict) -> dict:
    """Escritura no-recibo (registro de línea, cola, cursor de PR) del mismo punto.

    No toma `launch_lock`: quien la llama ya lo tiene, y los escritores de
    recibos pasan por `transicionar`. Centraliza `write_request` para que en
    `scripts/dw/` y en `pr_watch.py` solo haya un escritor.
    """
    import inbox  # perezoso: inbox importa dw.lineas

    inbox.write_request(str(path), datos)
    return datos
