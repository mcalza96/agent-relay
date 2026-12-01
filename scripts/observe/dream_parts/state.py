#!/usr/bin/env python3
"""Partes de `observe.dream` · Estado del dream: métricas, cursor, firmas agregadas y paquete.

Código movido sin cambios de comportamiento (ESTRUCTURA-CORTE-DREAM).
"""
from __future__ import annotations

import datetime
import json
import os
import observe.observe as observa_mod
import core.records as registros
from core.signatures import _filas_jsonl


DIR = ".sesiones"
DREAM = "dream"
CURSOR = "cursor.json"
METRICAS = "metricas.jsonl"
GATES = "gates.jsonl"
PROPUESTOS = "umbrales-propuestos.json"
ESQUEMA_PAQUETE = 2


def _rutas(gestion: str) -> tuple[str, str, str]:
    base = os.path.join(gestion, DIR, DREAM)
    return (os.path.join(gestion, DIR, METRICAS),
            os.path.join(base, CURSOR), base)


def _leer_filas(gestion: str) -> list[dict]:
    """Filas de `metricas.jsonl` por el punto único; ausente sigue lanzando."""
    lectura = registros.leer(gestion, "metricas")
    if lectura.ausente:
        raise ValueError(f"sin {METRICAS} en {gestion}/{DIR}")
    return lectura.eventos


def _leer_cursor(gestion: str) -> int:
    """Posición: filas de metricas.jsonl ya procesadas. 0 sin cursor."""
    _, cursor, _ = _rutas(gestion)
    try:
        with open(cursor, encoding="utf-8") as f:
            datos = json.load(f)
    except FileNotFoundError:
        return 0
    except (ValueError, OSError) as e:
        raise ValueError(f"cursor corrupto ({cursor}): {e}")
    filas = datos.get("filas") if isinstance(datos, dict) else None
    if (isinstance(filas, bool) or not isinstance(filas, int)
            or filas < 0):
        raise ValueError(f"cursor corrupto ({cursor}): "
                         "se espera '{\"filas\": N}'")
    return filas


def _nuevas(filas: list[dict], procesadas: int) -> list[dict]:
    """Filas aún no procesadas, por posición (metricas.jsonl es append-only)."""
    if procesadas > len(filas):
        raise ValueError("cursor más allá del final de metricas.jsonl "
                         f"({procesadas} > {len(filas)} filas)")
    return filas[procesadas:]


def _agregar(filas: list[dict]) -> list[dict]:
    """Firmas agregadas por (clase, clave): n, devs, tickets, 3 archivos."""
    grupos: dict[tuple[str, str], dict] = {}
    for fila in filas:
        dev = fila.get("gen_ai.conversation.id")
        ticket = fila.get("ticket")
        archivo = fila.get("archivo")
        firmas = fila.get("firmas") or []
        if not isinstance(firmas, list):
            continue
        for firma in firmas:
            if not isinstance(firma, dict):
                continue
            clase = firma.get("clase")
            clave = firma.get("clave")
            if not clase or not clave:
                continue
            g = grupos.setdefault((clase, clave), {
                "clase": clase, "clave": clave, "n": 0,
                "devs": set(), "tickets": set(), "archivos": []})
            try:
                g["n"] += int(firma.get("n", 1))
            except (TypeError, ValueError):
                g["n"] += 1
            if dev:
                g["devs"].add(dev)
            if ticket:
                g["tickets"].add(ticket)
            if archivo and archivo not in g["archivos"] and len(g["archivos"]) < 3:
                g["archivos"].append(archivo)
    out = []
    for (clase, clave) in sorted(grupos):
        g = grupos[(clase, clave)]
        devs = len(g["devs"])
        out.append({"clase": clase, "clave": clave, "n": g["n"], "devs": devs,
                    "tickets": sorted(g["tickets"]), "archivos": g["archivos"],
                    "punto_critico": devs >= 2})
    return out


def _linea_firma(f: dict) -> str:
    marca = "[punto crítico] " if f["punto_critico"] else ""
    tickets = ",".join(f["tickets"]) if f["tickets"] else "-"
    return (f"{marca}{f['clase']} | {f['clave']} | "
            f"n={f['n']} devs={f['devs']} tickets={tickets}")


def estado(gestion: str) -> str:
    """Sesiones nuevas desde el cursor, firmas por clase, marca >=2 devs."""
    filas = _leer_filas(gestion)
    procesadas = _leer_cursor(gestion)
    nuevas = _nuevas(filas, procesadas)
    if not nuevas:
        return "sesiones nuevas: 0\nsin filas nuevas desde el cursor.\n"
    agregadas = _agregar(nuevas)
    por_clase: dict[str, dict] = {}
    devs_clase: dict[str, set] = {}
    for fila in nuevas:
        dev = fila.get("gen_ai.conversation.id")
        for firma in fila.get("firmas") or []:
            if isinstance(firma, dict) and firma.get("clase") and dev:
                devs_clase.setdefault(firma["clase"], set()).add(dev)
    for f in agregadas:
        c = por_clase.setdefault(f["clase"], {"firmas": 0, "n": 0})
        c["firmas"] += 1
        c["n"] += f["n"]
    lineas = [f"sesiones nuevas: {len(nuevas)}",
              f"desde: {'origen' if procesadas == 0 else f'fila {procesadas}'}",
              "firmas por clase:"]
    for clase in sorted(por_clase):
        c = por_clase[clase]
        criticas = sum(1 for f in agregadas
                       if f["clase"] == clase and f["punto_critico"])
        marca = " [punto crítico]" if criticas else ""
        lineas.append(f"- {clase}: {c['firmas']} firma(s), "
                      f"n={c['n']}, devs={len(devs_clase.get(clase, set()))}{marca}")
    lineas.append("firmas:")
    lineas.extend(f"- {_linea_firma(f)}" for f in agregadas)
    return "\n".join(lineas) + "\n"


def _escribir_json(path: str, datos: dict) -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(datos, f, ensure_ascii=False, indent=2, sort_keys=True)
        f.write("\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def _resumen_seguro(funcion, gestion: str) -> str:
    """Resumen de `ciclo`/`pmpo` para el paquete: lee, sin tumbar preparar."""
    try:
        return funcion(gestion)
    except (ValueError, OSError):
        return f"{funcion.__name__}: sin datos en {gestion}\n"


def preparar(gestion: str) -> str:
    """Escribe el paquete con las filas nuevas y mueve el cursor."""
    # Resolución perezosa: `ciclo` y `pmpo` viven en partes hermanas.
    from .cycle import ciclo
    from .pmpo import pmpo
    filas = _leer_filas(gestion)
    _, cursor_path, base = _rutas(gestion)
    procesadas = _leer_cursor(gestion)
    nuevas = _nuevas(filas, procesadas)
    if not nuevas:
        return "sin filas nuevas: cursor sin cambios.\n"
    desde_fila = procesadas
    hasta_fila = len(filas)
    inicios = sorted(f["inicio"] for f in nuevas
                     if isinstance(f.get("inicio"), str))
    hasta = inicios[-1] if inicios else None
    desde = inicios[0] if inicios else None
    fecha = (hasta[:10] if hasta
             else datetime.datetime.now().astimezone().date().isoformat())
    nombre = f"{desde_fila}-{hasta_fila}.json"
    agregadas = _agregar(nuevas)
    paquete = {"desde": desde, "hasta": hasta,
               "desde_fila": desde_fila, "hasta_fila": hasta_fila,
               "sesiones": len(nuevas), "firmas": agregadas,
               "bloqueo_primera_vez": sum(
                   1 for f in nuevas if f.get("bloqueo_primera_vez")),
               "gates": observa_mod.gates_resumen(
                   _filas_jsonl(gestion, GATES)),
               "ciclo": _resumen_seguro(ciclo, gestion),
               "pmpo": _resumen_seguro(pmpo, gestion),
               "esquema": ESQUEMA_PAQUETE}
    paquete_path = os.path.join(base, fecha, nombre)
    _escribir_json(paquete_path, paquete)
    _escribir_json(cursor_path, {"filas": hasta_fila})
    rel = os.path.join(DIR, DREAM, fecha, nombre)
    return (f"paquete: {rel} ({len(nuevas)} sesiones, "
            f"{len(agregadas)} firmas)\ncursor: fila {hasta_fila}\n")
