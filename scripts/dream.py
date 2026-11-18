#!/usr/bin/env python3
"""Disparo manual del dream con cursor (épica DREAM, F3). Sin cron: el dueño
decide cuándo soñar.

Uso:
    python3 scripts/dream.py estado <gestion>    # sesiones nuevas desde el
                                                 # cursor, firmas por clase,
                                                 # marca las que tocan >=2 devs
    python3 scripts/dream.py preparar <gestion>  # escribe
                                                 # .sesiones/dream/<fecha>/
                                                 # paquete.json y mueve el cursor

Cursor estilo Letta (`last_processed_message_id`):
`.sesiones/dream/cursor.json = {"hasta": "<inicio ISO de la última fila>"}`.

Supuestos (PLAN F3, forma de la fila en `scripts/archivo_sesiones.py`):
- `<gestion>/.sesiones/metricas.jsonl`: una fila por sesión archivada, con
  `inicio` (ISO), `firmas` ([{clase, clave, n, ...}]), `ticket`, `archivo` y
  `gen_ai.conversation.id`.
- Cada sesión archivada cuenta como un dev distinto (un intento de agente):
  `devs` = sesiones distintas que tocan la firma. `n` = suma de ocurrencias.
  Una firma con `devs >= 2` es «punto crítico» visible, no impuesto.
- `<fecha>` del paquete = fecha de `hasta` (la última fila leída, `[:10]`),
  no la fecha de corrida: el paquete queda determinado por los datos.
- `preparar` sin filas nuevas no escribe nada y no mueve el cursor
  (re-ejecutable sin duplicar).
- `propuestas_previas` lista los paquetes ya preparados (F4 los evalúa);
  sin F4 es solo el inventario de `*/paquete.json` previos con su
  `hasta` y su conteo de sesiones.

No toca F4–F8, `metricas()` ni su esquema, cron ni `wake.py`.
"""
from __future__ import annotations

import datetime
import json
import os
import sys

DIR = ".sesiones"
DREAM = "dream"
CURSOR = "cursor.json"
METRICAS = "metricas.jsonl"
PAQUETE = "paquete.json"
ESQUEMA_PAQUETE = 1


def _rutas(gestion: str) -> tuple[str, str, str]:
    base = os.path.join(gestion, DIR, DREAM)
    return (os.path.join(gestion, DIR, METRICAS),
            os.path.join(base, CURSOR), base)


def _leer_filas(gestion: str) -> list[dict]:
    path, _, _ = _rutas(gestion)
    try:
        with open(path, encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        raise ValueError(f"sin {METRICAS} en {gestion}/{DIR}")
    filas = []
    for i, linea in enumerate(lineas, 1):
        if not linea.strip():
            continue
        try:
            fila = json.loads(linea)
        except ValueError:
            raise ValueError(f"{METRICAS} línea {i}: JSON inválido")
        if isinstance(fila, dict):
            filas.append(fila)
    return filas


def _inicio_dt(fila: dict) -> datetime.datetime | None:
    inicio = fila.get("inicio")
    if not isinstance(inicio, str) or not inicio:
        return None
    try:
        dt = datetime.datetime.fromisoformat(inicio)
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=datetime.timezone.utc)
    return dt


def _leer_cursor(gestion: str) -> str | None:
    _, cursor, _ = _rutas(gestion)
    try:
        with open(cursor, encoding="utf-8") as f:
            datos = json.load(f)
    except FileNotFoundError:
        return None
    except (ValueError, OSError) as e:
        raise ValueError(f"cursor corrupto ({cursor}): {e}")
    hasta = datos.get("hasta") if isinstance(datos, dict) else None
    if not isinstance(hasta, str) or _inicio_dt({"inicio": hasta}) is None:
        raise ValueError(f"cursor corrupto ({cursor}): sin 'hasta' ISO")
    return hasta


def _nuevas(filas: list[dict], hasta: str | None) -> list[dict]:
    """Filas con inicio posterior al cursor (estrictamente mayor)."""
    tope = _inicio_dt({"inicio": hasta}) if hasta else None
    out = []
    for fila in filas:
        dt = _inicio_dt(fila)
        if dt is None:
            continue
        if tope is None or dt > tope:
            out.append(fila)
    out.sort(key=lambda f: (_inicio_dt(f), f.get("gen_ai.conversation.id") or ""))
    return out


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
    hasta = _leer_cursor(gestion)
    nuevas = _nuevas(filas, hasta)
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
              f"desde: {hasta if hasta else 'origen'}",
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


def _propuestas_previas(base: str, fecha: str) -> list[dict]:
    previas = []
    if not os.path.isdir(base):
        return previas
    for nombre in sorted(os.listdir(base)):
        if nombre == fecha:
            continue
        path = os.path.join(base, nombre, PAQUETE)
        if not os.path.isfile(path):
            continue
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (ValueError, OSError):
            continue
        if isinstance(datos, dict):
            previas.append({"paquete": f"{nombre}/{PAQUETE}",
                            "hasta": datos.get("hasta"),
                            "sesiones": datos.get("sesiones")})
    return previas


def _escribir_json(path: str, datos: dict) -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(datos, f, ensure_ascii=False, indent=2, sort_keys=True)
        f.write("\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def preparar(gestion: str) -> str:
    """Escribe el paquete con las filas nuevas y mueve el cursor."""
    filas = _leer_filas(gestion)
    _, cursor_path, base = _rutas(gestion)
    hasta_previo = _leer_cursor(gestion)
    nuevas = _nuevas(filas, hasta_previo)
    if not nuevas:
        return "sin filas nuevas: cursor sin cambios.\n"
    hasta = max(f["inicio"] for f in nuevas
                if isinstance(f.get("inicio"), str))
    fecha = hasta[:10]
    agregadas = _agregar(nuevas)
    paquete = {"desde": hasta_previo, "hasta": hasta,
               "sesiones": len(nuevas), "firmas": agregadas,
               "propuestas_previas": _propuestas_previas(base, fecha),
               "esquema": ESQUEMA_PAQUETE}
    paquete_path = os.path.join(base, fecha, PAQUETE)
    _escribir_json(paquete_path, paquete)
    _escribir_json(cursor_path, {"hasta": hasta})
    rel = os.path.join(DIR, DREAM, fecha, PAQUETE)
    return (f"paquete: {rel} ({len(nuevas)} sesiones, "
            f"{len(agregadas)} firmas)\ncursor: {hasta}\n")


def main(argv: list[str]) -> int:
    if len(argv) != 3 or argv[1] not in ("estado", "preparar"):
        sys.stderr.write(f"Uso: {argv[0]} {{estado|preparar}} <gestion>\n")
        return 2
    try:
        sys.stdout.write(estado(argv[2]) if argv[1] == "estado"
                         else preparar(argv[2]))
    except ValueError as e:
        sys.stderr.write(f"dream.py: {e}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))