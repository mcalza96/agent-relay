#!/usr/bin/env python3
"""Disparo manual del dream con cursor (épica DREAM, F3). Sin cron: el dueño
decide cuándo soñar.

Uso:
    python3 scripts/dream.py estado <gestion>    # sesiones nuevas desde el
                                                 # cursor, firmas por clase,
                                                 # marca las que tocan >=2 devs
    python3 scripts/dream.py preparar <gestion>  # escribe
                                                 # .sesiones/dream/<fecha>/
                                                 # <desde_fila>-<hasta_fila>.json
                                                 # y mueve el cursor

Cursor posicional: `.sesiones/dream/cursor.json = {"filas": N}` (cantidad de
filas de `metricas.jsonl` ya procesadas; el archivo es append-only). Las filas
nuevas son `filas[N:]`, sin comparar inicios: una sesión con inicio anterior
archivada después del cursor igual se procesa.

Paquete único por corrida: `.sesiones/dream/<fecha>/<desde_fila>-<hasta_fila>.json`
(`<fecha>` = fecha de `hasta`, el mayor inicio ISO del lote; si el lote no trae
inicios válidos, la fecha de corrida). Reintentar tras una caída regenera el
mismo nombre con contenido idéntico (el cursor solo avanza al escribir el
paquete nuevo).

Supuestos (PLAN F3, forma de la fila en `scripts/archivo_sesiones.py`):
- `<gestion>/.sesiones/metricas.jsonl`: una fila por sesión archivada, con
  `inicio` (ISO), `firmas` ([{clase, clave, n, ...}]), `ticket`, `archivo` y
  `gen_ai.conversation.id`.
- Cada sesión archivada cuenta como un dev distinto (un intento de agente):
  `devs` = sesiones distintas que tocan la firma. `n` = suma de ocurrencias.
  Una firma con `devs >= 2` es «punto crítico» visible, no impuesto.
- `preparar` sin filas nuevas no escribe nada y no mueve el cursor
  (re-ejecutable sin duplicar).
- `propuestas_previas` lista los demás paquetes ya preparados (F4 los evalúa);
  sin F4 es solo el inventario de `<fecha>/<rango>.json` previos con su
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
ESQUEMA_PAQUETE = 2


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


def _paquetes(base: str) -> list[tuple[str, dict]]:
    """Todos los paquetes (<fecha>/<rango>.json) con sus datos."""
    out = []
    if not os.path.isdir(base):
        return out
    for fecha in sorted(os.listdir(base)):
        d = os.path.join(base, fecha)
        if not os.path.isdir(d):
            continue
        for nombre in sorted(os.listdir(d)):
            if not nombre.endswith(".json"):
                continue
            path = os.path.join(d, nombre)
            try:
                with open(path, encoding="utf-8") as f:
                    datos = json.load(f)
            except (ValueError, OSError):
                continue
            if isinstance(datos, dict):
                out.append((f"{fecha}/{nombre}", datos))
    return out


def _propuestas_previas(base: str, propio: str) -> list[dict]:
    return [{"paquete": rel, "hasta": datos.get("hasta"),
             "sesiones": datos.get("sesiones")}
            for rel, datos in _paquetes(base) if rel != propio]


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
               "propuestas_previas": _propuestas_previas(
                   base, f"{fecha}/{nombre}"),
               "esquema": ESQUEMA_PAQUETE}
    paquete_path = os.path.join(base, fecha, nombre)
    _escribir_json(paquete_path, paquete)
    _escribir_json(cursor_path, {"filas": hasta_fila})
    rel = os.path.join(DIR, DREAM, fecha, nombre)
    return (f"paquete: {rel} ({len(nuevas)} sesiones, "
            f"{len(agregadas)} firmas)\ncursor: fila {hasta_fila}\n")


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