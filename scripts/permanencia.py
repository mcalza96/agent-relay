#!/usr/bin/env python3
"""PERMANENCIA-POR-ESTADO: avisa cuando un pedido se queda pegado en un estado.

Las reglas son datos: `REGLAS` es una tabla de `(nombre, umbral, detector)` y
`revisar` devuelve una línea por hallazgo. Agregar una permanencia futura es
agregar una fila. Los umbrales viven en `umbrales.py`, no aquí.

Solo lectores únicos: la cola la abre `gate_cola._leer` y los recibos
`dw.nucleo.recibos`. Este módulo no interpreta por su cuenta el JSONL de la
cola ni los archivos de entrega. Ninguna excepción de lectura tumba al barrido.
"""
from __future__ import annotations

import datetime
import os
import time

import gate_cola
import ruteo
import umbrales
from dw import nucleo


def _fin_epoch(fila: dict) -> float | None:
    """Epoch del `fin` ISO de una fila; None si no hay fecha legible."""
    fin = fila.get("fin")
    if not isinstance(fin, str) or not fin.strip():
        return None
    try:
        return datetime.datetime.fromisoformat(fin).timestamp()
    except (TypeError, ValueError):
        return None


def _orden(fila: dict, indice: int = 0) -> tuple:
    """Clave de orden por `seq`, con el orden del archivo como desempate."""
    seq = fila.get("seq")
    if isinstance(seq, (int, float)) and not isinstance(seq, bool):
        return (float(seq), indice)
    return (float("-inf"), indice)


def _terminal(fila: dict) -> bool:
    """Una fila con estado final (no encolada ni corriendo)."""
    estado = fila.get("estado")
    return (isinstance(estado, str) and bool(estado)
            and estado not in gate_cola.VIVOS)


def _primera_linea(detalle) -> str:
    """Una sola línea de detalle, sin saltos ni espacios sobrantes."""
    if not isinstance(detalle, str) or not detalle.strip():
        return ""
    return detalle.strip().splitlines()[0].strip()


def _gate_verde_sin_pr(root: str, ahora: float, filas: list, recibos: dict,
                       umbral: float) -> list[str]:
    """Última entrega ok por pedido, con recibo entregado y sin PR."""
    entregas: dict = {}
    registros: dict = {}
    for indice, fila in enumerate(filas):
        if not isinstance(fila, dict):
            continue
        pedido = fila.get("request_id")
        if not pedido or not _terminal(fila):
            continue
        orden = _orden(fila, indice)
        if fila.get("tipo") == "entrega" and fila.get("estado") == "ok":
            fin = _fin_epoch(fila)
            if fin is not None and (pedido not in entregas
                                    or orden >= entregas[pedido][0]):
                entregas[pedido] = (orden, fila, fin)
        elif fila.get("tipo") == "registro":
            if pedido not in registros or orden >= registros[pedido][0]:
                registros[pedido] = (orden, fila)

    salidas: list[str] = []
    for pedido, (_o, fila, fin) in sorted(entregas.items()):
        datos = recibos.get(pedido)
        if not isinstance(datos, dict):
            continue  # recibo sin fila de cola: no se inventa edad
        if datos.get("status") != "delivered":
            continue
        if datos.get("pr") not in (None, "", False, 0):
            continue
        if datos.get("retenido"):
            continue
        minutos = (ahora - fin) / umbrales.SEG_POR_MIN
        if minutos < umbral:
            continue
        ticket = fila.get("ticket")
        ultimo = registros.get(pedido)
        if ultimo is None:
            registro = "sin intento"
        else:
            estado = str(ultimo[1].get("estado") or "?")
            registro = f"{estado} {_primera_linea(ultimo[1].get('detalle'))}".strip()
        n = int(minutos)
        texto = (f"gate verde sin PR: {ticket or pedido} pedido {pedido} hace "
                 f"{n} min (gate {fila.get('id') or '?'}); "
                 f"último registro: {registro}")
        ruteo.enviar(root, "estado", "permanencia", texto,
                     ticket=ticket, desde=fin)
        salidas.append(f"gate-verde-sin-pr: {ticket or pedido} pedido "
                       f"{pedido} hace {n} min")
    return salidas


def _registro_error_racha(root: str, ahora: float, filas: list, recibos: dict,
                          umbral: float) -> list[str]:
    """Errores de infraestructura seguidos en pedidos distintos."""
    import inbox
    import roles

    registros = []
    for indice, fila in enumerate(filas):
        if (isinstance(fila, dict) and fila.get("tipo") == "registro"
                and _terminal(fila)):
            registros.append((_orden(fila, indice), fila))
    if len(registros) < umbral:
        return []
    cola = [fila for _o, fila in sorted(registros, key=lambda par: par[0])]
    racha = cola[-umbral:]
    if any(fila.get("estado") != "error" for fila in racha):
        return []  # `rojo` es veredicto; `ok` corta la racha
    pedidos = [fila.get("request_id") for fila in racha]
    if any(not pedido for pedido in pedidos) or len(set(pedidos)) != len(pedidos):
        return []  # un reintento del mismo pedido no es racha

    primera, ultima = racha[0], racha[-1]
    marca = f"racha-registro {primera.get('id') or '?'}"
    ids = ", ".join(str(fila.get("id") or "?") for fila in racha)
    texto = (f"[bloqueo] registrar-pr falla por infraestructura en "
             f"{len(racha)} pedidos seguidos ({ids}): "
             f"{_primera_linea(ultima.get('detalle'))}. Marca: {marca}")
    buzon = roles.tecnica(root)
    if not any(marca in (mensaje.text or "")
               for mensaje in inbox.messages(root, buzon)):
        ruteo.enviar(root, "tecnico", "permanencia", texto, pm=buzon)
    # Mientras la racha siga siendo la cola, el push al dueño va por el
    # mecanismo común de estado sostenido.
    ruteo.enviar(root, "estado", "permanencia", texto, ticket="REGISTRO-PR",
                 desde=_fin_epoch(primera))
    return [f"registro-error-racha: {marca}"]


REGLAS = (
    ("gate-verde-sin-pr", umbrales.gate_verde_sin_pr_min, _gate_verde_sin_pr),
    ("registro-error-racha", umbrales.registro_error_racha, _registro_error_racha),
)


def revisar(root: str, ahora=None) -> list[str]:
    """Recorre `REGLAS`; nunca tumba el barrido aunque una lectura esté rota."""
    ts = time.time() if ahora is None else float(ahora)
    try:
        gestion = os.path.dirname(os.path.abspath(root))
        filas = gate_cola._leer(gestion)
        recibos = {pid: datos for pid, datos, _ruta in nucleo.recibos(root)}
    except Exception as exc:
        return [f"error {type(exc).__name__}: {exc}"]

    salidas: list[str] = []
    for nombre, umbral, detector in REGLAS:
        try:
            salidas.extend(detector(root, ts, filas, recibos, umbral))
        except Exception as exc:
            salidas.append(f"error {nombre}: {type(exc).__name__}: {exc}")
    return salidas
