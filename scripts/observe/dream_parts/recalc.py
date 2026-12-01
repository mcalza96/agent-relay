#!/usr/bin/env python3
"""Partes de `observe.dream` · Re-derivación de firmas desde el `.gz` de cada sesión.

Código movido sin cambios de comportamiento (ESTRUCTURA-CORTE-DREAM).
"""
from __future__ import annotations

from .state import DIR, METRICAS, _rutas
import json
import os
import core.session_archive as archivo_sesiones
import core.signatures as firmas


def _eventos_gz(path_gz: str) -> tuple[list[dict], int, list[str]]:
    """Eventos F2 + compactados + errores de turno desde el .gz.

    Solo mira filas `session_message` de asistente (y cuenta las
    `compaction`); la forma evento sale de `archivo_sesiones` (punto
    único, sin duplicar su construcción). Los errores de turno salen de
    `data.error` (misma lectura que archivar).
    """
    import gzip
    eventos: list[dict] = []
    errores: list[str] = []
    compactados = 0
    try:
        gz = gzip.open(path_gz, "rt", encoding="utf-8")
    except OSError as e:
        raise ValueError(f"sin .gz legible ({path_gz}): {e}")
    try:
        for linea in gz:
            if not linea.strip():
                continue
            try:
                obj = json.loads(linea)
            except ValueError:
                raise ValueError(f".gz inválido ({path_gz}): línea no JSON")
            if (not isinstance(obj, dict)
                    or obj.get("tabla") != "session_message"):
                continue
            fila = obj.get("fila")
            if not isinstance(fila, dict):
                continue
            tipo = fila.get("type")
            if tipo == "compaction":
                compactados += 1
                continue
            if tipo is not None and tipo != "assistant":
                continue
            datos = fila.get("data")
            if not isinstance(datos, dict):
                continue
            errores += archivo_sesiones._errores_turno([datos])
            for parte in archivo_sesiones._partes_tool(datos):
                eventos.append(archivo_sesiones._evento(
                    archivo_sesiones._nombre_herramienta(parte), parte))
    except OSError as e:
        raise ValueError(f"sin .gz legible ({path_gz}): {e}")
    finally:
        gz.close()
    return eventos, compactados, errores


# Clases que `recalcular` deja de preservar (DREAM-PODA las borra): las
# re-derivables salen del .gz/log y el resto (`relanzamiento`,
# `retrabajo_preview`, `uso_cli`, `atipico`) ya no existe.
_CLASES_FUERA = frozenset({"relanzamiento", "retrabajo_preview",
                           "uso_cli", "atipico"})


def _firmas_desde_archivo(fila: dict, eventos: list[dict], errores: list[str],
                          compactados: int, bloqueos: str,
                          con_bloqueos: bool) -> tuple[list[dict], int]:
    """Firmas re-derivadas con el `firmas.py` vigente (punto único).

    `repeticion`, `error_herramienta`, `error_turno` y `compactacion` salen
    del `.gz`; `bloqueo_guard` (solo reincidencia) y la primera vez salen
    de `inbox/.bloqueos.log` (el `.gz` no trae el log del guard). Sin log
    se conservan las `bloqueo_guard` y la primera vez viejas.
    """
    nuevas: list[dict] = []
    nuevas += firmas.repeticion(eventos)
    nuevas += firmas.error_herramienta(eventos)
    nuevas += firmas.error_turno(errores)
    nuevas += firmas.compactacion(compactados)
    sid = fila.get("gen_ai.conversation.id")
    if con_bloqueos:
        nuevas += firmas.bloqueo_guard(bloqueos, sid)
        primera = firmas.bloqueo_primera_vez(bloqueos, sid)
    else:
        nuevas += [f for f in (fila.get("firmas") or [])
                   if isinstance(f, dict) and f.get("clase") == "bloqueo_guard"]
        primera = fila.get("bloqueo_primera_vez", 0)
    for f in (fila.get("firmas") or []):
        if (isinstance(f, dict) and f.get("clase")
                not in ("repeticion", "error_herramienta", "error_turno",
                        "compactacion", "bloqueo_guard")
                and f.get("clase") not in _CLASES_FUERA):
            nuevas.append(f)
    return nuevas, primera


def recalcular(gestion: str) -> str:
    """Re-deriva las firmas de cada fila desde su `.gz` (idempotente).

    Reescribe `metricas.jsonl` vía temporal+rename solo si alguna fila
    cambió; no toca cursor ni `.gz`. `.gz` faltante/ilegible o fila sin
    `archivo`: la fila queda igual (línea original byte-idéntica) y se
    informa en la salida, nunca se borra nada.
    """
    path, _, _ = _rutas(gestion)
    try:
        with open(path, encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        raise ValueError(f"sin {METRICAS} en {gestion}/{DIR}")
    try:
        with open(os.path.join(gestion, "inbox", ".bloqueos.log"),
                  encoding="utf-8") as f:
            bloqueos = f.read()
        con_bloqueos = True
    except OSError:
        bloqueos, con_bloqueos = "", False
    nuevas_lineas = []
    recalculadas = omitidas = 0
    antes = despues = 0
    detalle: list[str] = []
    for i, linea in enumerate(lineas, 1):
        if not linea.strip():
            nuevas_lineas.append(linea)
            continue
        try:
            fila = json.loads(linea)
        except ValueError:
            raise ValueError(f"{METRICAS} línea {i}: JSON inválido")
        if not isinstance(fila, dict):
            nuevas_lineas.append(linea)
            continue
        viejas = fila.get("firmas")
        if not isinstance(viejas, list):
            viejas = []
        vieja_primera = fila.get("bloqueo_primera_vez", 0)
        gz_rel = fila.get("archivo")
        gz = (os.path.join(gestion, gz_rel)
              if isinstance(gz_rel, str) and gz_rel else "")
        try:
            if not gz:
                raise ValueError("fila sin archivo")
            eventos, compactados, errores = _eventos_gz(gz)
        except ValueError as e:
            nuevas_lineas.append(linea)
            omitidas += 1
            detalle.append(f"- fila {i} "
                           f"({fila.get('gen_ai.conversation.id') or '?'}): "
                           f"igual ({e})")
            antes += len(viejas)
            despues += len(viejas)
            continue
        nuevas, primera = _firmas_desde_archivo(
            fila, eventos, errores, compactados, bloqueos, con_bloqueos)
        antes += len(viejas)
        despues += len(nuevas)
        recalculadas += 1
        if nuevas == viejas and primera == vieja_primera:
            nuevas_lineas.append(linea)
        else:
            fila["firmas"] = nuevas
            fila["bloqueo_primera_vez"] = primera
            nuevas_lineas.append(json.dumps(fila, ensure_ascii=False))
    if nuevas_lineas != lineas:
        tmp = path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            f.write("\n".join(nuevas_lineas) + "\n")
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)
    salida = [f"recalculadas: {recalculadas} de {len(lineas)} filas",
              f"omitidas: {omitidas}", *detalle,
              f"firmas: antes {antes} después {despues}"]
    if not con_bloqueos:
        salida.append("bloqueos.log ausente: bloqueo_guard se conserva")
    return "\n".join(salida) + "\n"
