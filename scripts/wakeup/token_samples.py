#!/usr/bin/env python3
"""Productor de muestras de tokens de PO/PM (PANEL-TOKENS, M-2671).

Movimiento puro desde `observe/observa_devs.py`: `muestrear_tokens`,
`ruta_muestras` y lo que usan (`totales_sesion`, `_detalle_tokens`, el lector
por defecto y el relevo de sesion) viven aca sin cambios de logica. Lo llama
`wake.despertar` (M-2666); `observe_devs` solo lee el archivo de muestras.
"""

from __future__ import annotations

import datetime
import json
import os

import core.thresholds as umbrales
from core.adapters_dir import dir_adapters

# PULSO-TOKENS (enmienda del dueño): PO/PM no cierran, así que el fondo toma
# totales cada 10 min como máximo y escribe la diferencia contra la muestra
# anterior en `.sesiones/tokens.jsonl`. El último total vive en un estado
# aparte; sin dato la fila dice `null`, nunca 0.
MUESTRA_INTERVALO_S = umbrales.tokens_muestreo_cada_s
TOKEN_CLAVES = ("entrada", "cache", "salida")


def ruta_muestras(gestion: str) -> str:
    return os.path.join(gestion, ".sesiones", "tokens-muestras.json")


def _dev_lector_puerto(nombre: str, root: str):
    """El adapter del harness por el puerto (el nombre viene de los datos)."""
    import harness as puerto
    return puerto.cargar(dir_adapters(), nombre).crear(root)


def _detalle_tokens(lector, sid: str) -> tuple[dict | None, str | None]:
    """Totales y modelo de UNA sesión, en una sola lectura del puerto.

    Punto único de lectura del fondo (PULSO-TOKENS): ni el panel ni el
    muestreador abren la base ni el transcript. Sin capacidad, sin sesión,
    sin totales o sin modelo devuelve `(None, None)` — nunca ceros ni un
    modelo inventado. El `lector` lo da el puerto; los tests usan un doble.
    """
    try:
        detalle = lector.detalle_sesion(sid) or {}
    except Exception:
        return None, None
    brutos = detalle.get("totales") or {}
    claves = ("entrada", "cache", "salida")
    totales = ({c: brutos[c] for c in claves}
               if all(isinstance(brutos.get(c), int)
                      and not isinstance(brutos.get(c), bool) for c in claves)
               else None)
    modelo = detalle.get("modelo")
    return totales, modelo if isinstance(modelo, str) and modelo else None


def totales_sesion(lector, sid: str) -> dict | None:
    """Totales de tokens de UNA sesión, leídos por el puerto del harness.

    Envoltura del punto único para los llamadores que solo quieren números.
    """
    return _detalle_tokens(lector, sid)[0]


def _rotar_si_corresponde(root: str, buzon: str, sid: str, cache: int, lector,
                          *, repo: str, tope: int) -> bool:
    """Renueva un PM sobre el tope por el puerto público (M-2330).

    El puerto (`lector`) observa el estado y las sesiones y ejecuta el relevo
    con `lector.renovar`: el núcleo no arma rutas de adapters, no nombra
    harnesses ni lanza procesos (R1). Sin ese método no hay relevo.
    """
    import wakeup.sessions as pm_sessions

    try:
        renovar = lector.renovar
    except AttributeError:
        return False

    def aplicar(_root, pm, actual):
        return renovar(_root, pm, actual, repo=repo)

    def despertar(_root, pm):
        import wakeup.wake as despertar
        despertar.despertar(_root, pm, crear=lambda *_: lector)

    return pm_sessions.rotar_sobre_tope(root, buzon, sid, cache, puerto=lector,
                                        renovar=aplicar, despertar=despertar,
                                        tope=tope)


def muestrear_tokens(gestion: str, *, ahora=None, crear_lector=None) -> list[dict]:
    """Una pasada del muestreador de PO/PM; devuelve las filas escritas.

    La invoca el despertar del rol por gestión (PANEL-TOKENS, M-2666); el
    panel ya no la llama. `crear_lector` y `ahora` son los dobles de los candados.
    """
    import wakeup.sessions as pm_sessions
    import core.projects as proyectos
    import core.records as registros
    import core.roles as roles
    import core.thresholds as umbrales
    ahora = ahora or datetime.datetime.now().astimezone()
    ts, root = ahora.timestamp(), os.path.join(gestion, "inbox")
    estado = ruta_muestras(gestion)
    # PM-SESION-ROTA (M-2330): el tope vive en [topes] del proyecto, no en
    # sessions.py. El repo principal es un dato; el puerto resuelve el relevo.
    try:
        repo = next((e.get("repo") for e in proyectos.lista()
                     if pm_sessions.home(e.get("repo"), root)), None)
    except Exception:
        repo = None
    tope = umbrales.leer(repo)["pm_rotar_tokens"]
    try:
        with open(estado, encoding="utf-8") as f:
            muestras = json.load(f)
        if not isinstance(muestras, dict):
            muestras = {}
    except (OSError, ValueError):
        muestras = {}
    crear = crear_lector or _dev_lector_puerto
    lectores: dict = {}
    escritas: list[dict] = []
    for buzon, entry in sorted(pm_sessions.registry(root).items()):
        if not isinstance(entry, dict) or entry.get("creating"):
            continue
        sid, nombre = entry.get("id"), entry.get("harness")
        if not sid or not nombre:
            continue
        anterior = muestras.get(sid)
        if (isinstance(anterior, dict)
                and ts - (anterior.get("ts") or 0) < MUESTRA_INTERVALO_S):
            continue
        if nombre not in lectores:
            try:
                lectores[nombre] = crear(nombre, root)
            except Exception as exc:
                lectores[nombre] = exc
        lector = lectores[nombre]
        totales, modelo_detalle = ((None, None) if isinstance(lector, Exception)
                                   else _detalle_tokens(lector, sid))
        base = (anterior or {}).get("totales")
        dif = None
        if (isinstance(base, dict) and isinstance(totales, dict)
                and all(isinstance(base.get(c), int) for c in TOKEN_CLAVES)):
            d = {c: totales[c] - base[c] for c in TOKEN_CLAVES}
            dif = d if all(v >= 0 for v in d.values()) else None
        muestras[sid] = {"ts": ts, "totales": totales}
        if anterior is None and totales is not None:
            continue  # primera muestra con dato: solo línea base
        if totales is None and base is None and anterior is not None:
            continue  # ya se informó CIEGO para esta sesión
        fila = {
            "ts": ahora.isoformat(timespec="seconds"),
            "rol": "po" if buzon == roles.po(root) else "pm",
            "buzon": buzon, "harness": nombre,
            "modelo": entry.get("modelo") or modelo_detalle,
            "sesion": sid, "tokens": dif, "totales": totales,
        }
        # PM-SESION-ROTA (M-2311): sobre el tope se marca la muestra y se intenta
        # el relevo solo si el puerto observa un momento seguro (fail-closed).
        cache = totales.get("cache") if isinstance(totales, dict) else None
        if (pm_sessions.managed(buzon) and roles.es_pm(buzon)
                and buzon != roles.po(root) and isinstance(cache, int)
                and not isinstance(cache, bool) and cache > tope):
            fila["rotar"] = True
            muestras[sid]["rotar"] = cache
            if not isinstance(lector, Exception) and repo:
                _rotar_si_corresponde(root, buzon, sid, cache, lector,
                                      repo=repo, tope=tope)
        # TOKENS-SIN-HUECO: si el fondo no corrió en 2 intervalos o más, el delta
        # acumulado no es de un día: se acota para que el panel no lo adscriba a hoy.
        prev_ts = anterior.get("ts") if isinstance(anterior, dict) else None
        if isinstance(prev_ts, (int, float)) and ts - prev_ts > 2 * MUESTRA_INTERVALO_S:
            fila["hueco"] = True
            fila["desde"] = datetime.datetime.fromtimestamp(
                prev_ts, ahora.tzinfo).isoformat(timespec="seconds")
            fila["hasta"] = fila["ts"]
        escritas.append(fila)
    if muestras:
        os.makedirs(os.path.dirname(estado), exist_ok=True)
        tmp = estado + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(muestras, f, ensure_ascii=False, sort_keys=True)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, estado)
    if escritas:
        ruta = registros.ruta(gestion, "tokens")
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "a", encoding="utf-8") as f:
            for fila in escritas:
                f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")
    return escritas
