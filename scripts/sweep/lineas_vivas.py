#!/usr/bin/env python3
"""Líneas con pedido vivo y clave estable de los avisos del barrido.

RELOJ-SIN-REPOSO R7: saqué de `sweep.py` la detección de línea viva y la clave
estable del dedup, para que la fachada quede bajo el tope de 1000 líneas con
margen. Misma conducta: los mismos lectores y el mismo fail-closed.

R9: el dedup por buzón (`avisar_nuevos`) vive aquí junto a su clave estable;
en `sweep.py` solo quedan las llamadas. Sentencias normales, sin compactar.
"""
from __future__ import annotations

import json
import os

import messaging.mailbox as inbox
import core.roles as roles
import messaging.routing as ruteo
from core.lecturas import items_nuevos
from core.records import VIVOS, launch_records, recibos


def linea_con_pedido_vivo(root: str, name: str) -> bool:
    """Línea con dev vivo o recibo en `lanzado`/`en_gate`: no es descartable."""
    por_id = {e.get("id"): e.get("linea") for e in launch_records(root)}
    for pid, datos, _ruta in recibos(root):
        if datos.get("status") in VIVOS and (datos.get("linea") or por_id.get(pid)) == name:
            return True
    try:
        corriendo = {t for ts in inbox.devs_corriendo(root).values() for t in ts}
    except Exception:
        return False
    return any(e.get("linea") == name and e.get("ticket") in corriendo
               for e in launch_records(root))


def clave_resto(resto: str) -> str:
    """Identidad estable del resto: el texto varía, la clave no."""
    partes = resto.split()
    if resto.startswith("rama huerfana"):
        return "rama:" + (partes[2] if len(partes) > 2 else resto)
    return "linea:" + (partes[1] if resto.startswith("linea ") else resto)


def avisar_nuevos(root: str, marca: str, claves: list[str], mensaje,
                  clave_de=None) -> list[str]:
    """Dedup por buzón con `items_nuevos` y marca en `root`; avisa solo lo nuevo.

    `mensaje(nuevos)` arma el texto; retorna los ítems nuevos. `clave_de` da la
    identidad estable del hecho (el texto varía: «hace 2 dias»); con `claves`
    vacía la marca se borra y el estado siguiente vuelve a contar.
    """
    ruta = os.path.join(root, marca)
    vistos: dict = {}
    try:
        with open(ruta, encoding="utf-8") as f:
            datos = json.loads(f.read())
        if isinstance(datos, dict):
            vistos = datos
    except (OSError, ValueError):
        pass
    ids = [clave_de(c) if clave_de else c for c in claves]
    nuevos_ids = set(items_nuevos(vistos, roles.po(root), ids))
    nuevos = [c for c, i in zip(claves, ids) if i in nuevos_ids]
    try:
        if claves:
            with open(ruta, "w", encoding="utf-8") as f:
                json.dump(vistos, f)
        elif os.path.isfile(ruta):
            os.remove(ruta)
    except OSError:
        pass
    if nuevos:
        ruteo.enviar(root, "decision", "barrido", mensaje(nuevos))
    return nuevos
