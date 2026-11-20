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
    python3 scripts/dream.py recalcular <gestion>
                                        # re-deriva las firmas de cada fila de
                                        # metricas.jsonl desde su .gz con el
                                        # firmas.py vigente y reescribe atómico
                                        # (temporal+rename), sin tocar cursor
                                        # ni .gz; .gz faltante/ilegible -> la
                                        # fila queda igual y se informa
    python3 scripts/dream.py validar <paquete> [<paquete> ...]
                                        # clasifica las propuestas del paquete
                                        # (las redacta claude a mano, flujo
                                        # manual dueño M-181): aceptadas en
                                        # stdout; con rechazos sale 1. No muta
                                        # los paquetes.
    python3 scripts/dream.py efecto <gestion> <clase|clave> <merge>
                                        # frecuencia por 100 sesiones de la
                                        # firma antes/después del merge
                                        # (<merge> = SHA del merge commit o
                                        # fecha ISO). Si bajó: «efecto real»
                                        # (sale 0); si no: la firma
                                        # «vuelve al paquete» (sale 1).
                                        # No muta nada.
    python3 scripts/dream.py umbrales <gestion> [<gestion> ...]
                                        # propone (sin escribir el archivo de
                                        # umbrales) el p90 de duración de
                                        # tickets sanos y de gates sanos por
                                        # proyecto (n >= 20) o global; escribe
                                        # .sesiones/dream/umbrales-propuestos.json
                                        # y una línea por métrica en stdout.
    python3 scripts/dream.py validar-atipicos <gestion>
                                        # valida las entradas `causas` de
                                        # .sesiones/dream/causas.json (cita
                                        # literal en la sesión archivada,
                                        # catálogo cerrado); sale 1 con rechazos.
    python3 scripts/dream.py ciclo <gestion>
                                        # lanzar → main por ticket con 4
                                        # tramos (dev, espera, rework, merge):
                                        # mediana y p90 por tramo + tabla.
                                        # Solo lee.
    python3 scripts/dream.py informe-proyecto <gestion>
                                        # causas de proyecto en llano en
                                        # <gestion>/dream/informe-<fecha>.md
    python3 scripts/dream.py informe-mantenedor <gestion> [...]
                                        # causas relay de las gestiones en
                                        # dream/informe-mantenedor-<fecha>.md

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
import glob
import json
import math
import os
import re
import statistics
import subprocess
import sys

import archivo_sesiones
import firmas
import inbox as inbox_mod
import observa as observa_mod
import umbrales as umbrales_mod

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
    atipicos = (_atipicos_ticket(nuevas, _vigente(gestion, TICKET_ACTUAL))
                + _atipicos_gate(gestion, desde, hasta,
                                 _vigente(gestion, GATE_ACTUAL)))
    paquete = {"desde": desde, "hasta": hasta,
               "desde_fila": desde_fila, "hasta_fila": hasta_fila,
               "sesiones": len(nuevas), "firmas": agregadas,
               "atipicos": atipicos,
               "propuestas_previas": _propuestas_previas(
                   base, f"{fecha}/{nombre}"),
               "esquema": ESQUEMA_PAQUETE}
    paquete_path = os.path.join(base, fecha, nombre)
    _escribir_json(paquete_path, paquete)
    _escribir_json(cursor_path, {"filas": hasta_fila})
    rel = os.path.join(DIR, DREAM, fecha, nombre)
    return (f"paquete: {rel} ({len(nuevas)} sesiones, "
            f"{len(agregadas)} firmas)\ncursor: fila {hasta_fila}\n")


def _es_vacio(valor) -> bool:
    """Falta o es puro espacio: para justificación y casos."""
    return not isinstance(valor, str) or not valor.strip()


def _firma_clave(prop) -> tuple | None:
    """(clase, clave) si la propuesta trae firma identificable."""
    firma = prop.get("firma") if isinstance(prop, dict) else None
    if not isinstance(firma, dict):
        return None
    clase, clave = firma.get("clase"), firma.get("clave")
    if not clase or not clave:
        return None
    return (str(clase), str(clave))


def _motivo(prop, vistas: set) -> str | None:
    """Motivo de rechazo o None si se acepta. Orden = ticket F4.

    Regla 1 («firma con propuesta abierta o mergeada»): el lote recibido
    más las firmas pre-cargadas de paquetes previos (ver `validar`): la
    primera propuesta vista para una firma se evalúa por mérito y las
    siguientes con la misma firma se rechazan como duplicadas (cuenten o
    no las anteriores como aceptadas: el paquete trae la firma dos veces).
    """
    if not isinstance(prop, dict):
        return "propuesta malformada (no es objeto)"
    clave = _firma_clave(prop)
    if clave is not None and clave in vistas:
        return "duplicada: firma con propuesta abierta o mergeada"
    try:
        devs = int(prop.get("devs"))
    except (TypeError, ValueError):
        devs = 0
    if devs < 2:
        rechazo = "devs < 2: una instancia no es patrón"
    else:
        escalon_crudo = prop.get("escalon")
        if isinstance(escalon_crudo, bool):
            return "propuesta malformada (escalon ausente o inválido)"
        try:
            escalon = int(escalon_crudo)
        except (TypeError, ValueError):
            return "propuesta malformada (escalon ausente o inválido)"
        if not 1 <= escalon <= 4:
            rechazo = "escalon fuera de rango (1-4)"
        elif escalon > 1 and _es_vacio(prop.get("por_que_no_mas_arriba")):
            rechazo = "escalon > 1 sin por_que_no_mas_arriba"
        elif escalon == 4:
            rechazo = "escalon 4: nunca llega a los agentes"
        elif (_es_vacio(prop.get("caso_positivo"))
                or _es_vacio(prop.get("caso_negativo"))):
            rechazo = "sin caso_positivo o caso_negativo"
        else:
            rechazo = None
    if clave is not None:
        vistas.add(clave)
    return rechazo


def _linea_validar(ruta: str, prop) -> str:
    if isinstance(prop, dict) and isinstance(prop.get("firma"), dict):
        base = f"{prop['firma'].get('clase')} | {prop['firma'].get('clave')}"
    else:
        base = "<sin firma>"
    return f"- {ruta}: {base}"


def _firmas_previas(ruta: str, datos: dict) -> set:
    """Firmas ya propuestas en paquetes previos (regla 1 entre corridas).

    Lee `propuestas_previas` del paquete: rutas relativas al directorio
    del paquete, mismo formato esquema 2. Un previo que no existe, es
    ilegible o no trae esquema 2 con lista `propuestas` se ignora: el
    inventario puede listar paquetes movidos o borrados y `validar` no
    debe caerse por eso (falla cerrado: esas firmas se evalúan por
    mérito en este lote en vez de bloquear la corrida).
    """
    firmas: set = set()
    previas = datos.get("propuestas_previas")
    if not isinstance(previas, list):
        return firmas
    base = os.path.dirname(os.path.abspath(ruta))
    for entrada in previas:
        rel = entrada.get("paquete") if isinstance(entrada, dict) else entrada
        if not isinstance(rel, str) or not rel:
            continue
        previo = rel if os.path.isabs(rel) else os.path.join(base, rel)
        try:
            with open(previo, encoding="utf-8") as f:
                anteriores = json.load(f)
        except (ValueError, OSError):
            continue
        if (not isinstance(anteriores, dict)
                or anteriores.get("esquema") != ESQUEMA_PAQUETE):
            continue
        propuestas = anteriores.get("propuestas")
        if not isinstance(propuestas, list):
            continue
        for prop in propuestas:
            clave = _firma_clave(prop)
            if clave is not None:
                firmas.add(clave)
    return firmas


def validar(rutas: list[str]) -> tuple[str, int]:
    """Clasifica las propuestas de paquetes con esquema 2.

    Recibe rutas explícitas (F4 no descubre paquetes) y no muta nada.
    Antes de evaluar cada paquete, precarga en `vistas` las firmas de
    las propuestas contenidas en sus `propuestas_previas`, para que una
    firma con propuesta abierta o mergeada en un paquete previo se
    rechace como duplicada también entre corridas.
    Devuelve (salida, rechazadas): la salida lista aceptadas, rechazadas
    con su regla y el contador de duplicadas.
    """
    if not rutas:
        raise ValueError("validar necesita al menos una ruta de paquete")
    vistas: set = set()
    aceptadas, rechazadas = [], []
    duplicadas = 0
    for ruta in rutas:
        try:
            with open(ruta, encoding="utf-8") as f:
                datos = json.load(f)
        except FileNotFoundError:
            raise ValueError(f"paquete no encontrado: {ruta}")
        except (ValueError, OSError) as e:
            raise ValueError(f"paquete inválido ({ruta}): {e}")
        if (not isinstance(datos, dict)
                or datos.get("esquema") != ESQUEMA_PAQUETE):
            raise ValueError(f"paquete inválido ({ruta}): "
                             f"se espera esquema {ESQUEMA_PAQUETE}")
        propuestas = datos.get("propuestas")
        if not isinstance(propuestas, list):
            raise ValueError(f"paquete inválido ({ruta}): "
                             "sin lista 'propuestas'")
        vistas |= _firmas_previas(ruta, datos)
        for prop in propuestas:
            motivo = _motivo(prop, vistas)
            linea = _linea_validar(ruta, prop)
            if motivo is None:
                linea += (f" | escalon={prop.get('escalon')}"
                          f" devs={prop.get('devs')}")
                aceptadas.append(linea)
            else:
                if motivo.startswith("duplicada"):
                    duplicadas += 1
                rechazadas.append(f"{linea}: {motivo}")
    lineas = [f"aceptadas: {len(aceptadas)}", *aceptadas,
              f"rechazadas: {len(rechazadas)}", *rechazadas,
              f"duplicadas: {duplicadas}"]
    return "\n".join(lineas) + "\n", len(rechazadas)


class _EfectoSinComparar(ValueError):
    """Falla de uso de `efecto`: sale 2, no 1 (ver `main`)."""


def _repo_dream() -> str:
    """Repo que contiene a `scripts/dream.py` (por ruta, no por cwd)."""
    return os.path.normpath(os.path.join(
        os.path.dirname(os.path.abspath(__file__)), ".."))


def _parse_iso(texto) -> datetime.datetime | None:
    """datetime del ISO o None si no parsea (acepta `Z` como UTC)."""
    if not isinstance(texto, str) or not texto.strip():
        return None
    try:
        return datetime.datetime.fromisoformat(
            texto.strip().replace("Z", "+00:00"))
    except ValueError:
        return None


def _consciente(dt: datetime.datetime) -> datetime.datetime:
    """Naive se asume UTC para poder comparar con inicios con zona."""
    if dt.tzinfo is None:
        return dt.replace(tzinfo=datetime.timezone.utc)
    return dt


def _fecha_merge(merge: str) -> datetime.datetime:
    """Fecha del merge: `git log` del SHA en el repo propio, o ISO directo.

    `git log` sale 128 si `<merge>` no es un objeto del repo (fecha o
    SHA inexistente); en ese caso se intenta ISO. Sin `git` disponible
    se cae a ISO igual. Si nada calza, «sin PR vinculado»
    (el vínculo firma→PR lo entrega cada medición, F4 no guarda
    número de PR en el paquete).
    """
    repo = _repo_dream()
    try:
        r = subprocess.run(
            ["git", "log", "-1", "--format=%cI", merge or ""],
            cwd=repo, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.SubprocessError):
        r = None
    if r is not None and r.returncode == 0:
        fecha = _parse_iso(r.stdout.strip())
        if fecha is not None:
            return fecha
    directa = _parse_iso(merge)
    if directa is not None:
        return directa
    raise _EfectoSinComparar(
        f"sin PR vinculado: merge '{merge}' no existe en el repo")


def efecto(gestion: str, firma_spec: str, merge: str) -> tuple[str, bool]:
    """Frecuencia por 100 sesiones de la firma antes/después del merge.

    Ventanas por `inicio`: `< merge` vs `>= merge`. Filas sin `inicio`
    ISO válido no se ubican en ventana y se ignoran. Frecuencia por
    lado = `100 * sesiones_que_tocan_la_firma / sesiones_en_ventana`.
    `f_after < f_before` (estricto) → «efecto real» (True); si no, la
    firma «vuelve al paquete» (False). No muta nada.
    """
    partes = firma_spec.split("|", 1) if isinstance(firma_spec, str) else []
    if len(partes) != 2 or not partes[0].strip() or not partes[1].strip():
        raise _EfectoSinComparar(
            f"firma malformada ({firma_spec!r}): "
            "se espera '<clase>|<clave>'")
    clase, clave = partes[0].strip(), partes[1].strip()
    fecha = _consciente(_fecha_merge(merge))
    filas = _leer_filas(gestion)
    antes_total = antes_tocan = despues_total = despues_tocan = 0
    for fila in filas:
        inicio = _parse_iso(fila.get("inicio")) if isinstance(fila, dict) else None
        if inicio is None:
            continue
        firmas = fila.get("firmas") or []
        toca = (isinstance(firmas, list) and any(
            isinstance(f, dict) and str(f.get("clase")) == clase
            and str(f.get("clave")) == clave for f in firmas))
        if _consciente(inicio) < fecha:
            antes_total += 1
            antes_tocan += toca
        else:
            despues_total += 1
            despues_tocan += toca
    if antes_total == 0 or despues_total == 0:
        lado = "antes" if antes_total == 0 else "después"
        raise _EfectoSinComparar(
            f"sin con qué comparar: ventana de {lado} con 0 sesiones "
            f"(merge {fecha.isoformat()})")
    f_before = 100 * antes_tocan / antes_total
    f_after = 100 * despues_tocan / despues_total
    real = f_after < f_before
    veredicto = ("efecto real" if real
                 else "la firma vuelve al paquete")
    salida = (f"firma: {clase} | {clave}\n"
              f"merge: {fecha.isoformat()}\n"
              f"antes: {antes_total} sesiones, {antes_tocan} tocan, "
              f"frecuencia={f_before:.1f} por 100 sesiones\n"
              f"después: {despues_total} sesiones, {despues_tocan} tocan, "
              f"frecuencia={f_after:.1f} por 100 sesiones\n"
              f"veredicto: {veredicto}\n")
    return salida, real


def _eventos_gz(path_gz: str) -> tuple[list[dict], int]:
    """Eventos F2 + compactados desde el .gz (misma lectura que archivar).

    Solo mira filas `session_message` de asistente (y cuenta las
    `compaction`); la forma evento sale de `archivo_sesiones` (punto
    único, sin duplicar su construcción).
    """
    import gzip
    eventos: list[dict] = []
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
            for parte in archivo_sesiones._partes_tool(datos):
                eventos.append(archivo_sesiones._evento(
                    archivo_sesiones._nombre_herramienta(parte), parte))
    except OSError as e:
        raise ValueError(f"sin .gz legible ({path_gz}): {e}")
    finally:
        gz.close()
    return eventos, compactados


def _firmas_desde_archivo(fila: dict, eventos: list[dict], compactados: int,
                          bloqueos: str, con_bloqueos: bool) -> list[dict]:
    """Firmas re-derivadas con el `firmas.py` vigente (punto único).

    `repeticion`, `uso_cli` y `compactacion` salen del `.gz`;
    `bloqueo_guard` sale de `inbox/.bloqueos.log` (el `.gz` no trae el
    log del guard). Sin log se conservan las `bloqueo_guard` viejas.
    `relanzamiento` y `retrabajo_preview` se conservan tal cual: dependen
    de la base (sesiones hermanas con el mismo ticket) y de reportes,
    no del `.gz` individual; re-derivarlas desde el archivo las
    corrompería (una fila con hermana aún sin archivar perdería su
    `relanzamiento`).
    """
    nuevas: list[dict] = []
    nuevas += firmas.repeticion(eventos)
    nuevas += firmas.uso_cli(eventos)
    nuevas += firmas.compactacion(compactados)
    if con_bloqueos:
        nuevas += firmas.bloqueo_guard(
            bloqueos, fila.get("gen_ai.conversation.id"))
    else:
        nuevas += [f for f in (fila.get("firmas") or [])
                   if isinstance(f, dict) and f.get("clase") == "bloqueo_guard"]
    for f in (fila.get("firmas") or []):
        if (isinstance(f, dict) and f.get("clase")
                not in ("repeticion", "uso_cli", "compactacion",
                        "bloqueo_guard")):
            nuevas.append(f)
    return nuevas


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
        gz_rel = fila.get("archivo")
        gz = (os.path.join(gestion, gz_rel)
              if isinstance(gz_rel, str) and gz_rel else "")
        try:
            if not gz:
                raise ValueError("fila sin archivo")
            eventos, compactados = _eventos_gz(gz)
        except ValueError as e:
            nuevas_lineas.append(linea)
            omitidas += 1
            detalle.append(f"- fila {i} "
                           f"({fila.get('gen_ai.conversation.id') or '?'}): "
                           f"igual ({e})")
            antes += len(viejas)
            despues += len(viejas)
            continue
        nuevas = _firmas_desde_archivo(fila, eventos, compactados,
                                       bloqueos, con_bloqueos)
        antes += len(viejas)
        despues += len(nuevas)
        recalculadas += 1
        if nuevas == viejas:
            nuevas_lineas.append(linea)
        else:
            fila["firmas"] = nuevas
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


# DREAM-UMBRALES §1 (dueño, M-189): p90 de duración de tickets sanos y gates
# sanos por proyecto; SOLO PROPONE (escribe umbrales-propuestos.json + stdout,
# nunca el archivo de umbrales: lo aplica el dueño editándolo).
UMBRAL_MIN_N = 20
VENTANA_DIAS = 30
# Claves del valor vigente en <gestion>/umbrales.json (ver `actual_s`):
# viven en POR_DEFECTO con 0 = sin umbral y se leen SOLO vía
# `umbrales.leer(gestion)` (chokepoint único, UMBRALES-DREAM).
TICKET_ACTUAL = "ticket_p90_s"
GATE_ACTUAL = "gate_p90_s"


def _filas_jsonl(gestion: str, nombre: str) -> list[dict]:
    """Filas dict de un jsonl bajo `.sesiones`; ausente = sin filas (aporta 0).

    La gestión sí debe existir (un typo no es «cero filas»). El JSON inválido
    falla en voz alta, como `_leer_filas` con metricas.jsonl.
    """
    if not os.path.isdir(gestion):
        raise ValueError(f"sin gestión: {gestion}")
    try:
        with open(os.path.join(gestion, DIR, nombre), encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return []
    filas = []
    for i, linea in enumerate(lineas, 1):
        if not linea.strip():
            continue
        try:
            fila = json.loads(linea)
        except ValueError:
            raise ValueError(f"{nombre} línea {i}: JSON inválido")
        if isinstance(fila, dict):
            filas.append(fila)
    return filas


# DREAM-DISPATCH M-296 (claude M-889): lector único de corridas de gate.
# `gates.jsonl` mezcla la corrida del gate con filas por etapa (MERGE-ETAPAS:
# previa-fusion, fusionado, rojo-sin-fix, mergear-total, con `resultado`
# propio que choca con el del gate: limpia/conflicto, total...). Solo la
# corrida cuenta para el dream: filas sin `etapa` (legado) o con `etapa`
# `fusionado`. Lo usan `_sanos_gate`, `_atipicos_gate` y `rework_pmpo`
# (vía `gates_pmpo`).
def _corridas_gate(filas: list[dict]) -> list[dict]:
    """Solo corridas de gate: sin etapa o con etapa `fusionado`."""
    return [f for f in filas
            if isinstance(f, dict)
            and (f.get("etapa") or "fusionado") == "fusionado"]


def _rojo_sin_fix_estado(fila: dict) -> str | None:
    """Veredicto de una fila `rojo-sin-fix` en vocabulario propio.

    `detecta` (resultado rojo: el gate falló sin el fix, lo esperado),
    `no-detecta` (resultado ok: pasó sin el fix, ningún test lo cubre),
    `tope` (no prueba nada y se deja pasar). None si la fila no es
    `rojo-sin-fix`. No usa ok/rojo: no choca con el `resultado` del gate.
    """
    if not isinstance(fila, dict) or fila.get("etapa") != "rojo-sin-fix":
        return None
    resultado = fila.get("resultado")
    if resultado == "rojo":
        return "detecta"
    if resultado == "ok":
        return "no-detecta"
    return "tope"


def _repo_de(gestion: str) -> str | None:
    """Repo git que contiene a la gestión (por `.git`), o None si no hay."""
    d = os.path.abspath(gestion)
    while True:
        if os.path.exists(os.path.join(d, ".git")):
            return d
        padre = os.path.dirname(d)
        if padre == d:
            return None
        d = padre


def _cambio_umbrales(gestion: str) -> datetime.datetime | None:
    """Cuándo se aplicó por última vez el archivo de umbrales del proyecto.

    Último commit que tocó `<gestion>/umbrales.json`; sin git, su mtime; sin
    archivo, None (la ventana cae al máximo de 30 días).
    """
    path = os.path.join(gestion, umbrales_mod.ARCHIVO)
    repo = _repo_de(gestion)
    if repo is not None and os.path.isfile(path):
        try:
            r = subprocess.run(
                ["git", "log", "-1", "--format=%cI", "--",
                 os.path.relpath(path, repo)],
                cwd=repo, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            r = None
        if r is not None and r.returncode == 0 and r.stdout.strip():
            fecha = _parse_iso(r.stdout.strip())
            if fecha is not None:
                return fecha
    try:
        return datetime.datetime.fromtimestamp(
            os.path.getmtime(path), tz=datetime.timezone.utc)
    except OSError:
        return None


def _ventana(gestion: str, ahora: datetime.datetime) -> tuple:
    """(desde, hasta): desde el último cambio de umbrales, máx 30 días."""
    minima = ahora - datetime.timedelta(days=VENTANA_DIAS)
    cambio = _cambio_umbrales(gestion)
    desde = _consciente(cambio) if cambio is not None else minima
    if desde < minima:
        desde = minima
    if desde > ahora:
        desde = ahora
    return desde, ahora


def _duracion(fila: dict):
    """duracion_s numérica o None (sin inventar números)."""
    d = fila.get("duracion_s")
    if isinstance(d, bool) or not isinstance(d, (int, float)):
        return None
    return d


def _en_ventana(fila: dict, desde, hasta) -> bool:
    inicio = _parse_iso(fila.get("inicio"))
    return inicio is not None and desde <= _consciente(inicio) <= hasta


def _sanos_ticket(filas: list[dict], desde, hasta) -> list:
    """Duraciones de tickets sanos: sesión dev cuyo ticket tuvo exactamente
    una sesión dev en todo el archivo (sin relanzamiento ni returned)."""
    por_ticket: dict = {}
    for fila in filas:
        if not isinstance(fila, dict) or fila.get("rol") != "dev":
            continue
        ticket = fila.get("ticket")
        if not ticket:
            continue
        por_ticket.setdefault(ticket, []).append(fila)
    durs = []
    for rs in por_ticket.values():
        if len(rs) != 1:
            continue
        fila = rs[0]
        if not _en_ventana(fila, desde, hasta):
            continue
        d = _duracion(fila)
        if d is not None:
            durs.append(d)
    return durs


def _sanos_gate(filas: list[dict], desde, hasta) -> list:
    """Duraciones de gates sanos: corridas (`_corridas_gate`) con ok."""
    durs = []
    for fila in _corridas_gate(filas):
        if not isinstance(fila, dict) or fila.get("resultado") != "ok":
            continue
        if not _en_ventana(fila, desde, hasta):
            continue
        d = _duracion(fila)
        if d is not None:
            durs.append(d)
    return durs


def _p90(vals: list):
    """p90 por rango más cercano (el elemento, sin interpolación)."""
    s = sorted(vals)
    k = math.ceil(0.9 * len(s)) - 1
    return s[max(0, min(k, len(s) - 1))]


def _vigente(gestion: str, clave: str):
    """Valor vigente vía el chokepoint `umbrales.leer`, o None si no hay.

    `0` = sin umbral (POR_DEFECTO): sin umbral vigente no hay atípicos,
    y `0` nunca se compara como umbral (`duracion_s > 0` sería «todo es
    atípico»). Un archivo inválido cae a los defaults vía `leer` (avisa
    con `[bloqueo]` por stderr), igual que el resto de los lectores.
    """
    valor = umbrales_mod.leer(gestion).get(clave)
    if isinstance(valor, bool) or not isinstance(valor, (int, float)):
        return None
    return valor or None


def _propuesta(durs: list, globales: list, actual) -> dict:
    """n >= 20 en la ventana → p90 del proyecto; si no, p90 global; global
    con n < 20 → sin propuesta (p90 null), se informa n."""
    if len(durs) >= UMBRAL_MIN_N:
        return {"p90_s": _p90(durs), "n": len(durs), "fuente": "proyecto",
                "actual_s": actual}
    if len(globales) >= UMBRAL_MIN_N:
        return {"p90_s": _p90(globales), "n": len(globales),
                "fuente": "global", "actual_s": actual}
    return {"p90_s": None, "n": len(globales), "fuente": "global",
            "actual_s": actual}


def _linea(gestion: str, metrica: str, prop: dict) -> str:
    actual = "sin umbral" if prop["actual_s"] is None else f"{prop['actual_s']} s"
    if prop["p90_s"] is None:
        return (f"{gestion}: {metrica}: sin propuesta "
                f"(n={prop['n']} en {prop['fuente']} < {UMBRAL_MIN_N})")
    return (f"{gestion}: {metrica}: actual {actual} → "
            f"propuesto {prop['p90_s']} s "
            f"({prop['fuente']}, n={prop['n']})")


def umbrales(gestiones: list[str]) -> str:
    """Propone el p90 de tickets y gates sanos por proyecto (solo propone).

    Escribe `<gestion>/.sesiones/dream/umbrales-propuestos.json` por gestión y
    devuelve una línea legible por métrica (actual → propuesto, fuente y n).
    Nunca escribe el archivo de umbrales.
    """
    if not gestiones:
        raise ValueError("umbrales necesita al menos una gestión")
    ahora = datetime.datetime.now().astimezone()
    lotes = []
    for gestion in gestiones:
        metricas = _filas_jsonl(gestion, METRICAS)
        gates = _filas_jsonl(gestion, GATES)
        desde, hasta = _ventana(gestion, ahora)
        lotes.append({"gestion": gestion, "desde": desde, "hasta": hasta,
                      "ticket": _sanos_ticket(metricas, desde, hasta),
                      "gate": _sanos_gate(gates, desde, hasta)})
    glob_ticket = [d for lote in lotes for d in lote["ticket"]]
    glob_gate = [d for lote in lotes for d in lote["gate"]]
    lineas = []
    for lote in lotes:
        gestion = lote["gestion"]
        prop_ticket = _propuesta(lote["ticket"], glob_ticket,
                                 _vigente(gestion, TICKET_ACTUAL))
        prop_gate = _propuesta(lote["gate"], glob_gate,
                               _vigente(gestion, GATE_ACTUAL))
        _escribir_json(os.path.join(gestion, DIR, DREAM, PROPUESTOS), {
            "fecha": ahora.isoformat(timespec="seconds"),
            "ventana": {"desde": lote["desde"].isoformat(timespec="seconds"),
                        "hasta": lote["hasta"].isoformat(timespec="seconds")},
            "ticket": prop_ticket, "gate": prop_gate})
        lineas.append(_linea(gestion, "ticket", prop_ticket))
        lineas.append(_linea(gestion, "gate", prop_gate))
    return "\n".join(lineas) + "\n"


# DREAM-ATIPICOS §2 (dueño, M-213): detección en `preparar` (ticket con
# `duracion_s` > umbral vigente, gate con `duracion_s` > p90 vigente o
# `resultado = tope`; campo `atipicos` del paquete, sin umbral no hay
# atípicos), evaluación por agente con entradas `causas`, `validar-atipicos`
# determinista (cita literal en la sesión archivada, catálogo cerrado),
# firma `{clase: "atipico", clave: <causa>}` con caso (1 sesión) vs patrón
# (≥2) vs sistémica (relay en ≥2 proyectos), e informes generados por código.
CAUSAS_ARCHIVO = "causas.json"
# Clave del mínimo de caracteres de la cita en <gestion>/umbrales.json (ver
# `POR_DEFECTO`): vive ahí, la aplica el dueño editándola; el dream la lee
# SOLO vía `umbrales.leer` (chokepoint único, UMBRALES-DREAM).
CITA_MINIMA = "cita_minima"


def _cita_minima(gestion: str):
    """Mínimo vigente de caracteres de la cita, vía `umbrales.leer`.

    Sin el archivo rigen los defaults en silencio; un archivo inválido cae
    a los defaults vía `leer` (avisa con `[bloqueo]` por stderr). Un valor
    no numérico cae al default sin tumbar la validación.
    """
    valor = umbrales_mod.leer(gestion).get(CITA_MINIMA)
    if isinstance(valor, bool) or not isinstance(valor, (int, float)):
        return umbrales_mod.POR_DEFECTO[CITA_MINIMA]
    return valor


def _atipicos_ticket(nuevas: list[dict], umbral) -> list[dict]:
    """Filas dev nuevas con `duracion_s` > umbral vigente. Sin umbral: [].

    No se inventa referencia: umbral None (sin `umbrales.json` o sin la
    clave) deja la lista vacía aunque haya duraciones grandes.
    """
    if umbral is None:
        return []
    out = []
    for fila in nuevas:
        if not isinstance(fila, dict) or fila.get("rol") != "dev":
            continue
        d = _duracion(fila)
        if d is None or d <= umbral:
            continue
        out.append({"tipo": "ticket", "ticket": fila.get("ticket"),
                    "sesion": fila.get("gen_ai.conversation.id"),
                    "archivo": fila.get("archivo"), "duracion_s": d,
                    "umbral_s": umbral})
    return out


def _atipicos_gate(gestion: str, desde: str | None, hasta: str | None,
                   umbral) -> list[dict]:
    """Corridas de gate en [desde, hasta] sobre el p90 vigente o tope.

    El `tope` cuenta aunque la duración falte o no pase el umbral; sin
    umbral vigente solo cuentan los topes. Sin ventana (paquete sin
    inicios válidos) no hay dónde ubicar filas de gate: [].
    """
    d0 = _parse_iso(desde) if desde else None
    h1 = _parse_iso(hasta) if hasta else None
    if d0 is None or h1 is None:
        return []
    d0, h1 = _consciente(d0), _consciente(h1)
    out = []
    for fila in _corridas_gate(_filas_jsonl(gestion, GATES)):
        if not isinstance(fila, dict):
            continue
        inicio = _parse_iso(fila.get("inicio"))
        if inicio is None:
            continue
        ahora = _consciente(inicio)
        if not (d0 <= ahora <= h1):
            continue
        d = _duracion(fila)
        tope = fila.get("resultado") == "tope"
        if not tope and (umbral is None or d is None or d <= umbral):
            continue
        out.append({"tipo": "gate", "ticket": fila.get("ticket"),
                    "sesion": None, "archivo": f"{DIR}/{GATES}",
                    "duracion_s": d, "umbral_s": umbral,
                    "resultado": fila.get("resultado")})
    return out


def _ruta_causas(gestion: str) -> str:
    _, _, base = _rutas(gestion)
    return os.path.join(base, CAUSAS_ARCHIVO)


def _leer_causas(gestion: str) -> list:
    """Entradas `causas` del agente (lista; archivo ausente = sin causas)."""
    try:
        with open(_ruta_causas(gestion), encoding="utf-8") as f:
            datos = json.load(f)
    except FileNotFoundError:
        return []
    except (ValueError, OSError) as e:
        raise ValueError(f"{CAUSAS_ARCHIVO} inválido: {e}")
    if not isinstance(datos, list):
        raise ValueError(f"{CAUSAS_ARCHIVO} inválido: "
                         "se espera una lista de causas")
    return datos


def _sesion_gz(gestion: str, sid: str) -> str | None:
    """Ruta del `.jsonl.gz` de la sesión bajo `<gestion>/.sesiones`."""
    base = os.path.join(gestion, DIR)
    for raiz, _, archivos in os.walk(base):
        if f"{sid}.jsonl.gz" in archivos:
            return os.path.join(raiz, f"{sid}.jsonl.gz")
    return None


def _cita_literal(gz_path: str, cita: str) -> bool:
    """La cita aparece tal cual en la sesión archivada (grep sobre el gz)."""
    import gzip
    try:
        with gzip.open(gz_path, "rt", encoding="utf-8",
                       errors="replace") as gz:
            return cita in gz.read()
    except OSError as e:
        raise ValueError(f"sin .gz legible ({gz_path}): {e}")


def motivo_causa(gestion: str, causa) -> str | None:
    """Motivo de rechazo de una entrada `causas` o None si se acepta.

    Orden = diseño §2: (1) la sesión existe en `.sesiones`, (2) la cita
    está literal en esa sesión, (3) la cita alcanza el mínimo de caracteres
    vigente (`cita_minima` en umbrales.json, default 20), (4) la causa es
    del catálogo (`otra` exige `descripcion`). El `origen` que traiga el
    agente se ignora: se deriva de la causa con `firmas.origen_causa`.
    """
    if not isinstance(causa, dict):
        return "causa malformada (no es objeto)"
    ev = causa.get("evidencia")
    sid = ev.get("sesion") if isinstance(ev, dict) else None
    cita = ev.get("cita") if isinstance(ev, dict) else None
    gz = (_sesion_gz(gestion, sid)
          if isinstance(sid, str) and sid else None)
    if gz is None:
        return f"sesion inexistente: {sid!r} no está en .sesiones"
    if not isinstance(cita, str) or not cita.strip():
        return "cita ausente o vacía"
    if not _cita_literal(gz, cita):
        return "cita ausente: no aparece literal en la sesión archivada"
    minimo = _cita_minima(gestion)
    if len(cita.strip()) < minimo:
        return (f"cita demasiado corta: {len(cita.strip())} < {minimo} "
                "caracteres")
    clave = causa.get("causa")
    if clave == "otra":
        if _es_vacio(causa.get("descripcion")):
            return "otra sin descripcion"
        return None
    if clave not in firmas.CAUSAS_ATIPICO:
        return f"causa fuera del catálogo: {clave!r}"
    return None


def _linea_causa(causa) -> str:
    if isinstance(causa, dict):
        return f"- {causa.get('sesion')}: {causa.get('causa')}"
    return "- <malformada>"


def validar_atipicos(gestion: str) -> tuple[str, int]:
    """Valida las entradas `causas` de la gestión (no muta nada).

    Solo las aceptadas alimentan firmas e informes; el `origen` se deriva
    de la causa. Devuelve (salida, rechazadas): con rechazos sale 1.
    """
    causas = _leer_causas(gestion)
    if not causas:
        return "sin causas: nada que validar.\n", 0
    aceptadas, rechazadas = [], []
    for causa in causas:
        motivo = motivo_causa(gestion, causa)
        linea = _linea_causa(causa)
        if motivo is None:
            origen = (firmas.origen_causa(causa.get("causa"))
                      if isinstance(causa, dict) else None)
            aceptadas.append(f"{linea} ({origen or 'por clasificar'})")
        else:
            rechazadas.append(f"{linea}: {motivo}")
    lineas = [f"aceptadas: {len(aceptadas)}", *aceptadas,
              f"rechazadas: {len(rechazadas)}", *rechazadas]
    return "\n".join(lineas) + "\n", len(rechazadas)


def firmas_atipico(causas: list[dict]) -> list[dict]:
    """Cada causa validada es una firma `{clase: "atipico", clave: causa}`.

    `n` = entradas, `devs` = sesiones distintas que tocan la causa
    (misma regla `devs >= 2` que el resto: punto crítico = patrón).
    `proyecto` lo pone quien junta gestiones, no el agente.
    """
    grupos: dict[str, dict] = {}
    for causa in causas:
        if not isinstance(causa, dict):
            continue
        clave = causa.get("causa")
        if not clave:
            continue
        g = grupos.setdefault(str(clave), {
            "n": 0, "sesiones": set(), "proyectos": set()})
        g["n"] += 1
        if causa.get("sesion"):
            g["sesiones"].add(causa["sesion"])
        if causa.get("proyecto"):
            g["proyectos"].add(causa["proyecto"])
    out = []
    for clave in sorted(grupos):
        g = grupos[clave]
        devs = len(g["sesiones"])
        out.append({"clase": firmas.CLASE_ATIPICO, "clave": clave,
                    "n": g["n"], "devs": devs,
                    "sesiones": sorted(g["sesiones"]),
                    "proyectos": sorted(g["proyectos"]),
                    "punto_critico": devs >= 2})
    return out


def _estado_causa(clave: str, sesiones: set, proyectos: set) -> str:
    """caso (1 sesión) vs patrón (≥2) vs sistémica (relay en ≥2 proyectos)."""
    if (clave != "otra"
            and firmas.origen_causa(clave) == "agent-relay"
            and len(proyectos) >= 2):
        return "sistémica"
    if len(sesiones) >= 2:
        return "patrón"
    return "caso"


def _propuesta_atipico(estado: str, clave: str) -> str:
    """Columna propuesta del informe: el código no redacta propuestas."""
    if estado == "sistémica":
        return "requiere propuesta de código (obligatoria, escalón 1)"
    if clave == "otra" and estado == "patrón":
        return "proponer agregar la causa al catálogo"
    if estado == "patrón":
        return "requiere propuesta de código (escalón 1 preferido)"
    return "— (caso: sin propuesta)"


def _causas_validadas(gestiones: list[str]) -> tuple[list[dict], int]:
    """Causas aceptadas de las gestiones, con `origen` y `proyecto`.

    Las rechazadas se excluyen (el informe solo usa validadas); devuelve
    (válidas, rechazadas). No muta nada.
    """
    validas, rechazadas = [], 0
    for gestion in gestiones:
        for causa in _leer_causas(gestion):
            if not isinstance(causa, dict):
                rechazadas += 1
                continue
            if motivo_causa(gestion, causa) is not None:
                rechazadas += 1
                continue
            copia = dict(causa)
            copia["origen"] = firmas.origen_causa(causa.get("causa"))
            copia["proyecto"] = os.path.basename(
                os.path.abspath(gestion))
            validas.append(copia)
    return validas, rechazadas


def _celda(texto) -> str:
    """Texto de una celda markdown (sin `|` ni saltos que rompan la tabla)."""
    return str(texto or "").replace("|", "/").replace("\n", " ")


def informe_mantenedor(gestiones: list[str],
                       destino: str | None = None) -> tuple[str, str]:
    """Junta las causas relay de las gestiones en el informe del mantenedor.

    Escribe `<gestion-mantenedor>/dream/informe-mantenedor-<fecha>.md`
    (ruta absoluta bajo la primera gestión, nunca relativo al cwd) o
    `destino`, y devuelve (resumen, destino). Sin causas relay validadas
    escribe el informe vacío igual (queda constancia de la corrida).
    """
    if not gestiones:
        raise ValueError("informe-mantenedor necesita al menos una gestión")
    validas, _ = _causas_validadas(gestiones)
    relay = [c for c in validas if c["origen"] == "agent-relay"
             or c.get("causa") == "otra"]
    grupos: dict[str, dict] = {}
    for causa in relay:
        g = grupos.setdefault(str(causa.get("causa")), {
            "n": 0, "proyectos": set(), "sesiones": set(),
            "evidencia": []})
        g["n"] += 1
        g["proyectos"].add(causa["proyecto"])
        if causa.get("sesion"):
            g["sesiones"].add(causa["sesion"])
        ev = causa.get("evidencia") or {}
        if (len(g["evidencia"]) < 3 and isinstance(ev, dict)
                and ev.get("sesion") and ev.get("cita")):
            g["evidencia"].append(f"{ev['sesion']}: {ev['cita']}")
    fecha = datetime.datetime.now().astimezone().date().isoformat()
    if destino is None:
        destino = os.path.join(os.path.abspath(gestiones[0]), "dream",
                               f"informe-mantenedor-{fecha}.md")
    lineas = [f"# Informe mantenedor de atípicos — {fecha}", "",
              ("causa | proyectos | atípicos | evidencia "
               "(sesión + cita) | estado | propuesta"),
              "|---|---|---|---|---|---|"]
    for clave in sorted(grupos):
        g = grupos[clave]
        estado = _estado_causa(clave, g["sesiones"], g["proyectos"])
        lineas.append(
            f"| {_celda(clave)} | {_celda(', '.join(sorted(g['proyectos'])))}"
            f" | {g['n']} | {_celda('; '.join(g['evidencia']))}"
            f" | {estado} | {_celda(_propuesta_atipico(estado, clave))} |")
    os.makedirs(os.path.dirname(destino) or ".", exist_ok=True)
    with open(destino, "w", encoding="utf-8") as f:
        f.write("\n".join(lineas) + "\n")
    resumen = (f"informe: {destino} "
               f"({len(relay)} causas relay, {len(grupos)} causas "
               f"distintas)\n")
    return resumen, destino


def informe_proyecto(gestion: str,
                     destino: str | None = None) -> tuple[str, str]:
    """Causas de proyecto en llano para la gestión (`dream/` va en git).

    Solo origen proyecto (+ `otra` por clasificar): patrón, cuántas
    veces y la recomendación (`leccion`). Sin rutas internas por
    construcción (nunca `archivo`, cita ni `.gz`). Devuelve
    (resumen, destino).
    """
    validas, _ = _causas_validadas([gestion])
    propias = [c for c in validas if c["origen"] == "proyecto"
               or c.get("causa") == "otra"]
    grupos: dict[str, dict] = {}
    for causa in propias:
        g = grupos.setdefault(str(causa.get("causa")), {
            "n": 0, "sesiones": set(), "lecciones": [],
            "descripcion": causa.get("descripcion")})
        g["n"] += 1
        if causa.get("sesion"):
            g["sesiones"].add(causa["sesion"])
        leccion = causa.get("leccion")
        if isinstance(leccion, str) and leccion.strip():
            normal = leccion.strip()
            if normal not in g["lecciones"] and len(g["lecciones"]) < 3:
                g["lecciones"].append(normal)
    fecha = datetime.datetime.now().astimezone().date().isoformat()
    nombre = os.path.basename(os.path.abspath(gestion))
    if destino is None:
        destino = os.path.join(gestion, "dream", f"informe-{fecha}.md")
    casos = sum(1 for c, g in grupos.items()
                if _estado_causa(c, g["sesiones"], {nombre}) == "caso")
    lineas = [f"# Atípicos del proyecto — {nombre} — {fecha}", "",
              f"{len(propias)} causas validadas "
              f"({casos} casos, {len(grupos) - casos} patrones).", ""]
    for clave in sorted(grupos):
        g = grupos[clave]
        estado = _estado_causa(clave, g["sesiones"], {nombre})
        titulo = (f"## otra — {estado}" if clave == "otra"
                  else f"## {clave} — {estado}")
        lineas.append(titulo)
        if clave == "otra" and g["descripcion"]:
            lineas.append(f"- Causa propuesta: {g['descripcion']}")
        lineas.append(f"- Veces: {g['n']} en "
                      f"{len(g['sesiones'])} sesiones.")
        for leccion in g["lecciones"]:
            lineas.append(f"- Recomendación: {leccion}")
        if estado == "patrón":
            lineas.append(f"- Propuesta: "
                          f"{_propuesta_atipico(estado, clave)}.")
        lineas.append("")
    os.makedirs(os.path.dirname(destino) or ".", exist_ok=True)
    with open(destino, "w", encoding="utf-8") as f:
        f.write("\n".join(lineas).rstrip() + "\n")
    resumen = (f"informe: {destino} "
               f"({len(propias)} causas, {len(grupos)} causas distintas)\n")
    return resumen, destino


# DREAM-CICLO (dueño vía claude M-673, PO M-245): lanzar → main por ticket
# con 4 tramos, solo datos existentes (lanzar, métricas, recibos):
# - dev: duracion_s de la primera sesión dev (metricas.jsonl).
# - espera: suma de (ts del relanzamiento − fin de la última sesión dev
#   previa); 0 sin relanzamientos. Las rondas intermedias son espera de
#   revisión del PM.
# - rework: suma de duracion_s desde la 2ª sesión dev; 0 con una sola.
# - merge: hora del commit verificado en main (`git log` en el proyecto
#   del recibo; cae al mtime del recibo cerrado si no está disponible)
#   − fin de la última sesión dev (revisión final + PR + preview +
#   mergear; el recibo no trae timestamps y su mtime cambia con
#   copia/retoque, así que el `git log` manda cuando se puede).
# total: hora del merge − primer lanzar. Sin lanzar con ts, sin sesión
# dev válida (inicio + duracion_s) o sin recibo cerrado: fila sin dato,
# no se inventa nada. Recibos huérfanos (id sin entrada en lanzar/log)
# se ignoran: el ticket no se adivina del formato del id.


def _ciclo_lanzamientos(gestion: str) -> dict:
    """(ts, id) por ticket desde inbox/.lanzar/log; líneas rotas se saltan."""
    out: dict = {}
    try:
        with open(os.path.join(gestion, "inbox", ".lanzar", "log"),
                  encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return out
    for linea in lineas:
        if not linea.strip():
            continue
        try:
            e = json.loads(linea)
        except ValueError:
            continue
        if not isinstance(e, dict) or not e.get("ticket"):
            continue
        ts = _parse_iso(e.get("ts"))
        rid = e.get("id") if isinstance(e.get("id"), str) else None
        if ts is None and rid is None:
            continue
        out.setdefault(str(e["ticket"]), []).append(
            (_consciente(ts) if ts is not None else None, rid))
    return out


def _ciclo_recibos(gestion: str) -> dict:
    """(mtime, status, sha-verificada, proyecto) por id de lanzamiento.

    `verified` es el HEAD de main al cerrar (el commit del merge) y
    `project` su repo: con ambos la hora del merge sale de `git log`
    (el mtime cambia con copia/retoque del recibo). Sin alguno de los
    dos se usa el mtime. Rotos se saltan."""
    out: dict = {}
    for path in sorted(glob.glob(os.path.join(
            gestion, "inbox", ".lanzar", "*.delivery"))):
        rid = os.path.basename(path)[:-len(".delivery")]
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (ValueError, OSError):
            continue
        if not isinstance(datos, dict):
            continue
        try:
            mtime = int(os.path.getmtime(path))
        except OSError:
            continue
        sha = datos.get("verified")
        if not (isinstance(sha, str) and len(sha) == 40
                and all(c in "0123456789abcdef" for c in sha)):
            sha = None
        proyecto = datos.get("project")
        if not isinstance(proyecto, str) or not proyecto:
            proyecto = None
        out[rid] = (mtime, datos.get("status"), sha, proyecto)
    return out


def _ciclo_hora_merge(proyecto: str | None, sha: str | None,
                      mtime: int) -> int:
    """Hora del merge en main, o el mtime del recibo si no se puede.

    `git log` local del commit verificado (sin red); cualquier falla
    (sin proyecto, sin sha, git ausente, sha desconocido) cae al mtime.
    """
    if proyecto is not None and sha is not None:
        try:
            r = subprocess.run(
                ["git", "-C", proyecto, "log", "-1", "--format=%ct", sha],
                capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            r = None
        if r is not None and r.returncode == 0:
            try:
                return int(r.stdout.strip())
            except ValueError:
                pass
    return mtime


def _ciclo_sesiones(filas: list[dict], ticket: str) -> list:
    """Sesiones dev válidas del ticket: inicio parseable + duracion_s
    numérica, ordenadas por (inicio, fila)."""
    out = []
    for i, fila in enumerate(filas):
        if not isinstance(fila, dict) or fila.get("rol") != "dev":
            continue
        if fila.get("ticket") != ticket:
            continue
        ini = _parse_iso(fila.get("inicio"))
        dur = _duracion(fila)
        if ini is None or dur is None:
            continue
        out.append((_consciente(ini), dur, i))
    out.sort(key=lambda s: (s[0], s[2]))
    return [(ini, dur) for ini, dur, _ in out]


def _ciclo_num(valor):
    """Entero si es integral (la mediana de n par puede dar .5)."""
    if isinstance(valor, float) and valor.is_integer():
        return int(valor)
    return valor


def _ciclo_stat(vals: list):
    """(mediana, p90) o (None, None) sin valores."""
    if not vals:
        return None, None
    return (_ciclo_num(statistics.median(vals)),
            _ciclo_num(_p90(vals)))


def ciclo(gestion: str) -> str:
    """Lanzar → main por ticket con 4 tramos + tabla. Solo lee, no muta."""
    filas = _leer_filas(gestion)
    lanzar = _ciclo_lanzamientos(gestion)
    recibos = _ciclo_recibos(gestion)
    por_id = {}
    for ticket, ls in lanzar.items():
        for _, rid in ls:
            if rid is not None:
                por_id[rid] = ticket
    tickets = sorted(set(lanzar)
                     | {f.get("ticket") for f in filas
                        if isinstance(f, dict) and f.get("rol") == "dev"
                        and f.get("ticket")})
    devs, esperas, reworks, merges = [], [], [], []
    tabla = []
    for ticket in tickets:
        ls = sorted(ts for ts, _ in lanzar.get(ticket, [])
                    if ts is not None)
        sesiones = _ciclo_sesiones(filas, ticket)
        mtimes = sorted(_ciclo_hora_merge(proyecto, sha, m)
                        for rid, (m, st, sha, proyecto)
                        in recibos.items()
                        if por_id.get(rid) == ticket and st == "closed")
        relanz = max(0, len(lanzar.get(ticket, [])) - 1)
        dev = espera = rework = merge = total = None
        if ls and sesiones and mtimes:
            durs = [d for _, d in sesiones]
            fines = [ini + datetime.timedelta(seconds=d)
                     for ini, d in sesiones]
            t_merge = max(mtimes)
            dev = _ciclo_num(durs[0])
            rework = _ciclo_num(sum(durs[1:]))
            gaps = []
            atribuible = True
            for L in ls[1:]:
                previas = [f for (ini, _), f in zip(sesiones, fines)
                            if ini < L]
                if not previas:
                    atribuible = False
                    break
                # Desde el fin real: un relanzamiento anterior al fin
                # (solape o skew entre relojes) esperó 0, nunca negativo.
                gaps.append(max(0, int((L - max(previas)).total_seconds())))
            if atribuible:
                espera = sum(gaps)
            merge = t_merge - int(max(fines).timestamp())
            total = t_merge - int(ls[0].timestamp())
        for tramo, vals in ((dev, devs), (espera, esperas),
                            (rework, reworks), (merge, merges)):
            if tramo is not None:
                vals.append(tramo)
        def celda(v):
            return "sin dato" if v is None else str(v)
        tabla.append(f"{ticket} | {celda(dev)} | {celda(espera)} | "
                     f"{celda(rework)} | {celda(merge)} | {celda(total)} | "
                     f"{relanz}")
    lineas = [f"ciclo: {gestion} ({len(tickets)} tickets)"]
    for nombre, vals in (("dev", devs), ("espera", esperas),
                         ("rework", reworks), ("merge", merges)):
        med, p90 = _ciclo_stat(vals)
        if med is None:
            lineas.append(f"{nombre}: sin dato")
        else:
            lineas.append(f"{nombre}: mediana {med} s, p90 {p90} s")
    lineas.append("ticket | dev_s | espera_s | rework_s | merge_s | "
                  "total_s | relanz")
    lineas.extend(tabla)
    return "\n".join(lineas) + "\n"


# DREAM-PMPO §1 (dueño vía claude M-767, PO M-272, fase 1, solo medir): PM
# y PO con datos existentes, sin instrumentar ni leer sesiones vivas.
# `pmpo <gestion>` cruza el buzón (<gestion>/inbox, vivo + archivo),
# `<gestion>/inbox/.wakes.log` (+ archivo) y `<gestion>/.sesiones/gates.jsonl`:
# 1. respuesta envío→ack (mediana y p90) por buzón; 2. [bloqueo] hasta su
# resolución; 3. rework por ticket (devoluciones de claude + gates rojos);
# 4. mensajes y wakes por ticket cerrado. Solo mide: sin umbrales ni avisos.
#
# Definiciones cerradas (prototipo en agent-relay, lo no separable no se
# inventa): respuesta = leído − enviado de cada mensaje con ambos sellos
# válidos (piso 0 ante skew, como DREAM-CICLO); resolución del bloqueo =
# primer mensaje posterior en el mismo buzón con otro remitente fuera del
# sistema (inbox.SISTEMA nunca responde, R5): posterior = sello mayor, o
# mismo minuto con id mayor (el sello tiene precisión de minuto; un id menor
# nunca resuelve aunque el sello alcance); ticket = archivo
# `epic-*/tickets/*.md` de la gestión (su nombre sin extensión); devolución =
# mensaje de `claude` cuya etiqueta inicial es `[devuelto]` o `[bloqueo]`
# (una cita en el cuerpo no cuenta) que nombra el ticket; gate rojo = corrida
# de gate (sin etapa o etapa `fusionado`, lector `_corridas_gate`) con
# resultado distinto de ok (rojo o tope); cerrado = aviso de
# `mergear` con `integrado: PR #N mergeado` que lo nombra, o fila `closed` en
# `epic-*/STATUS.md`.
ETIQUETA_INICIAL_PMPO = re.compile(r"^\s*\[([^\[\]]+)\]")
DEVOLUCION_PMPO = frozenset({"bloqueo", "devuelto"})
INTEGRADO_PMPO = re.compile(r"integrado:\s*PR\s*#\d+\s*mergeado",
                            re.IGNORECASE)
CERRADO_ESTADO_PMPO = re.compile(r"closed(?![\w-])")
ID_TICKET_PMPO = re.compile(r"^([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)")
NUM_MENSAJE_PMPO = re.compile(r"^M-(\d+)$")


def _es_devolucion_pmpo(texto: str) -> bool:
    """Etiqueta inicial `[devuelto]` o `[bloqueo]` (cita en el cuerpo no)."""
    m = ETIQUETA_INICIAL_PMPO.match(texto or "")
    return bool(m and m.group(1).strip().lower() in DEVOLUCION_PMPO)


def _num_mensaje_pmpo(mid: str) -> int | None:
    """Número del id `M-N` o None si no calza."""
    m = NUM_MENSAJE_PMPO.match(mid or "")
    return int(m.group(1)) if m else None


def tickets_pmpo(gestion: str) -> set[str]:
    """Conjunto de tickets: nombres (sin `.md`) de `epic-*/tickets/*.md`."""
    out = set()
    for path in glob.glob(os.path.join(gestion, "epic-*", "tickets",
                                       "*.md")):
        out.add(os.path.basename(path)[:-3])
    return out


def _cerrados_status_pmpo(gestion: str, tickets: set[str]) -> set[str]:
    """Tickets del conjunto con fila `closed` en `epic-*/STATUS.md`."""
    out = set()
    for path in sorted(glob.glob(os.path.join(gestion, "epic-*",
                                              "STATUS.md"))):
        try:
            with open(path, encoding="utf-8") as f:
                texto = f.read()
        except OSError:
            continue
        for linea in texto.splitlines():
            s = linea.strip()
            if not s.startswith("|"):
                continue
            celdas = [c.strip() for c in s.strip("|").split("|")]
            if len(celdas) < 4 or celdas[0].lower() == "ticket":
                continue
            m = ID_TICKET_PMPO.match(celdas[0])
            if (m and m.group(1) in tickets
                    and CERRADO_ESTADO_PMPO.match(celdas[3].strip())):
                out.add(m.group(1))
    return out


def cerrados_pmpo(grupos: dict[str, list], gestion: str,
                  tickets: set[str]) -> set[str]:
    """Tickets cerrados: aviso de `mergear` con integrado que los nombra, o
    fila `closed` en STATUS. `OK para mergear?` (pregunta, otro remitente)
    no cierra."""
    out = _cerrados_status_pmpo(gestion, tickets)
    for msgs in grupos.values():
        for m in msgs:
            if (m.sender == "mergear"
                    and INTEGRADO_PMPO.search(m.text or "")):
                for t in _tickets_pmpo(m.text, tickets):
                    out.add(t)
    return out


def _tickets_pmpo(texto: str, tickets: set[str]) -> list[str]:
    """Tickets del conjunto nombrados en el texto (M-N son mensajes).

    Búsqueda por conjunto, no extracción por regex: los nombres con
    minúscula o sin guion (DREAM-F2b, WAKES) nunca calzan con un patrón
    mayúsculas-con-guion. Los bordes evitan que un nombre prefijo de otro
    (DREAM-X en DREAM-XY) cuente.
    """
    if not texto or not tickets:
        return []
    return sorted(t for t in tickets
                  if t in texto and re.search(
                      r"(?<![A-Za-z0-9_-])" + re.escape(t)
                      + r"(?![A-Za-z0-9_-])", texto))


def _sello_pmpo(texto: str) -> datetime.datetime | None:
    """datetime del sello del buzón (formato inbox o ISO) o None."""
    if not isinstance(texto, str) or not texto.strip():
        return None
    try:
        return datetime.datetime.strptime(texto.strip(), inbox_mod.FMT)
    except ValueError:
        return _consciente(_parse_iso(texto)) if _parse_iso(texto) else None


def buzones_pmpo(root: str) -> dict[str, list]:
    """{buzón: [Message]} del vivo más el archivo (archivar mueve, no duplica).

    El vivo son los `*.md` directos de `root`; el archivo,
    `archivo/<buzón>-AAAA-MM.md` (mismo formato, ver inbox.ARCHIVED).
    """
    if not os.path.isdir(root):
        raise ValueError(f"sin buzón en {root}")
    grupos: dict[str, list] = {}
    for path in sorted(glob.glob(os.path.join(root, "*.md"))):
        buzon = os.path.basename(path)[:-3]
        grupos.setdefault(buzon, []).extend(
            inbox_mod.messages(root, buzon))
    arch = os.path.join(root, "archivo")
    if os.path.isdir(arch):
        for path in sorted(glob.glob(os.path.join(arch, "*.md"))):
            m = inbox_mod.ARCHIVED.match(os.path.basename(path))
            if not m:
                continue
            try:
                with open(path, encoding="utf-8") as f:
                    texto = f.read()
            except OSError:
                continue
            grupos.setdefault(m.group("pm"), []).extend(
                inbox_mod.parse(texto))
    return grupos


def gates_pmpo(gestion: str) -> list[dict]:
    """Corridas de gate de `.sesiones/gates.jsonl` (ausente = sin filas).

    Pasa por el lector único `_corridas_gate`: sin etapa o fusionado.
    """
    return _corridas_gate(_filas_jsonl(gestion, GATES))


def wakes_pmpo(root: str) -> list[tuple[str, list[str]]]:
    """[(buzón, [ids])] de cada `woke` del `.wakes.log` vivo + archivo.

    Misma lectura que inbox (stamp de 3 tokens, `woke <sid> for <ids>`);
    los ids viven en el buzón de la línea (M-N se repite entre buzones).
    """
    textos = []
    for path in ([os.path.join(root, ".wakes.log")]
                 + sorted(glob.glob(os.path.join(root, "archivo",
                                                 "wakes-*.log")))):
        try:
            with open(path, encoding="utf-8") as f:
                textos.append(f.read())
        except OSError:
            continue
    out = []
    for texto in textos:
        for raw in texto.splitlines():
            partes = raw.split()
            if len(partes) < 8:
                continue
            if partes[4] == "woke" and partes[6] == "for":
                out.append((partes[3], partes[7:]))
    return out


def _num_pmpo(valor) -> str:
    if valor is None:
        return "sin dato"
    f = float(valor)
    return str(int(f)) if f.is_integer() else f"{f:.1f}"


def respuesta_pmpo(grupos: dict[str, list]) -> dict[str, dict]:
    """{buzón: {n, mediana_s, p90_s}} del envío→ack (solo sellos válidos)."""
    out = {}
    for buzon in sorted(grupos):
        lats = []
        for m in grupos[buzon]:
            if m.unread:
                continue
            env, leido = _sello_pmpo(m.sent), _sello_pmpo(m.read)
            if env is None or leido is None:
                continue
            lats.append(max(0.0, (leido - env).total_seconds()))
        lats.sort()
        if not lats:
            out[buzon] = {"n": 0, "mediana_s": None, "p90_s": None}
        else:
            out[buzon] = {"n": len(lats),
                           "mediana_s": statistics.median(lats),
                           "p90_s": _p90(lats)}
    return out


def bloqueos_pmpo(grupos: dict[str, list]) -> list[dict]:
    """Un dict por bloqueo: buzón, id, segundos hasta la primera respuesta
    posterior en el mismo buzón con otro remitente fuera del sistema, o
    None/None sin resolución (nadie respondió después).

    Bloqueo = etiqueta inicial `[devuelto]` o `[bloqueo]` (un `[encargo]`
    que cita `'[bloqueo]'` en el cuerpo no cuenta). Posterior = sello mayor,
    o mismo minuto con id mayor; un id menor nunca resuelve. Los bloqueos
    del sistema (wake, check, barrido, lanzador) no cuentan
    como bloqueos: nunca exigen respuesta (R5 en inbox.py), son la escalada,
    no el trabajo detenido.
    """
    filas = []
    for buzon in sorted(grupos):
        fechados = sorted(((s, m) for m in grupos[buzon]
                           for s in [_sello_pmpo(m.sent)] if s is not None),
                          key=lambda par: par[0])
        for t0, m in fechados:
            if (m.sender in inbox_mod.SISTEMA
                    or not _es_devolucion_pmpo(m.text)):
                continue
            n0 = _num_mensaje_pmpo(m.id)
            fin = None
            for t1, r in fechados:
                if (t1 >= t0 and r is not m and r.sender != m.sender
                        and r.sender not in inbox_mod.SISTEMA):
                    n1 = _num_mensaje_pmpo(r.id)
                    if n0 is not None and n1 is not None:
                        if n1 <= n0:
                            continue
                    elif t1 <= t0:
                        continue
                    fin = (t1, r)
                    break
            if fin is None:
                filas.append({"buzon": buzon, "id": m.id, "segundos": None,
                              "resuelto_por": None})
            else:
                filas.append({"buzon": buzon, "id": m.id,
                              "segundos": max(
                                  0.0, (fin[0] - t0).total_seconds()),
                              "resuelto_por": fin[1].id})
    return filas


def rework_pmpo(grupos: dict[str, list], gates: list[dict],
               tickets: set[str]) -> list[dict]:
    """Por ticket: devoluciones de claude con etiqueta inicial
    `[devuelto]`/`[bloqueo]` que lo nombran +
    corridas de gate no-ok (`_corridas_gate`) de tickets del conjunto.

    Solo tickets con al menos una vuelta (un gate ok solo no es rework);
    `prs` = PRs con gate no-ok ordenados (vacío si solo hubo devolución).
    Un [aviso] de claude que nombra el ticket no es devolución.
    """
    devol: dict[str, int] = {}
    for msgs in grupos.values():
        for m in msgs:
            if m.sender != "claude":
                continue
            if not _es_devolucion_pmpo(m.text):
                continue
            for t in _tickets_pmpo(m.text, tickets):
                devol[t] = devol.get(t, 0) + 1
    rojos: dict[str, dict] = {}
    for fila in gates or []:
        if not isinstance(fila, dict) or fila.get("resultado") == "ok":
            continue
        t = fila.get("ticket")
        if not t or str(t) not in tickets:
            continue
        g = rojos.setdefault(str(t), {"n": 0, "prs": set()})
        g["n"] += 1
        if fila.get("pr") is not None:
            try:
                g["prs"].add(int(fila["pr"]))
            except (TypeError, ValueError):
                pass
    filas = []
    for t in sorted(set(devol) | set(rojos)):
        prs = sorted(rojos.get(t, {}).get("prs", set()))
        filas.append({"ticket": t, "devoluciones": devol.get(t, 0),
                      "gates_rojos": rojos.get(t, {"n": 0})["n"],
                      "prs": prs})
    return filas


def costo_pmpo(grupos: dict[str, list],
               wakes: list[tuple[str, list[str]]],
               tickets: set[str], cerrados: set[str]) -> list[dict]:
    """Por ticket cerrado: mensajes que lo nombran + wakes que los anunciaron.

    Los ids del wake viven en el buzón de su línea; un wake de otro buzón
    no cuenta aunque el número coincida. `cerrados` sale de `cerrados_pmpo`
    (aviso mergear o fila closed); sin cierre no sale.
    """
    propios: dict[str, set] = {}
    for buzon, msgs in grupos.items():
        for m in msgs:
            for t in _tickets_pmpo(m.text, tickets):
                propios.setdefault(t, set()).add((buzon, m.id))
    conteo: dict[str, int] = {}
    for buzon, ids in wakes or []:
        for mid in ids:
            for t in cerrados:
                if (buzon, mid) in propios.get(t, set()):
                    conteo[t] = conteo.get(t, 0) + 1
                    break
    return [{"ticket": t, "mensajes": len(propios.get(t, set())),
             "wakes": conteo.get(t, 0)} for t in sorted(cerrados)]


def pmpo(gestion: str) -> str:
    """Mide PM/PO con datos existentes (solo lee: buzón, wakes, gates)."""
    root = os.path.join(gestion, "inbox")
    grupos = buzones_pmpo(root)
    tickets = tickets_pmpo(gestion)
    resp = respuesta_pmpo(grupos)
    bloq = bloqueos_pmpo(grupos)
    rewr = rework_pmpo(grupos, gates_pmpo(gestion), tickets)
    cost = costo_pmpo(grupos, wakes_pmpo(root), tickets,
                      cerrados_pmpo(grupos, gestion, tickets))
    n_msgs = sum(len(v) for v in grupos.values())
    lineas = [f"pmpo: {gestion} ({len(grupos)} buzones, "
              f"{n_msgs} mensajes)",
              "respuesta envío→ack por buzón (s):"]
    for buzon in sorted(resp):
        r = resp[buzon]
        lineas.append(f"{buzon} | n={r['n']} | "
                      f"mediana={_num_pmpo(r['mediana_s'])} | "
                      f"p90={_num_pmpo(r['p90_s'])}")
    res = [b for b in bloq if b["segundos"] is not None]
    if res:
        vals = sorted(b["segundos"] for b in res)
        lineas.append(f"bloqueos: {len(bloq)} ({len(res)} resueltos, "
                      f"mediana={_num_pmpo(statistics.median(vals))}, "
                      f"p90={_num_pmpo(_p90(vals))}; "
                      f"{len(bloq) - len(res)} sin resolver)")
    else:
        lineas.append(f"bloqueos: {len(bloq)} "
                      f"({len(bloq) - len(res)} sin resolver)")
    for b in bloq:
        if b["segundos"] is None:
            lineas.append(f"{b['buzon']} {b['id']} | sin resolver")
        else:
            lineas.append(f"{b['buzon']} {b['id']} | "
                          f"{_num_pmpo(b['segundos'])} s | "
                          f"resuelto por {b['resuelto_por']}")
    lineas.append("rework por ticket "
                  "(devoluciones claude + gates rojos):")
    if not rewr:
        lineas.append("sin rework")
    for r in rewr:
        prs = ",".join(str(p) for p in r["prs"]) if r["prs"] else "-"
        lineas.append(f"{r['ticket']} | devoluciones={r['devoluciones']} | "
                      f"gates_rojos={r['gates_rojos']} | prs={prs}")
    lineas.append("costo por ticket cerrado (mensajes + wakes):")
    if not cost:
        lineas.append("sin tickets cerrados")
    for c in cost:
        lineas.append(f"{c['ticket']} | mensajes={c['mensajes']} | "
                      f"wakes={c['wakes']}")
    return "\n".join(lineas) + "\n"

# DREAM-DISPATCH (M-295, post-125): despacho por tabla. Agregar un comando
# es una línea en DESPACHO (más su argspec en _USO_ARGS, vigilado por el
# candado tabla-USO en test_dream.py): `main` y `USO` salen de acá, no de
# ramas `elif` ni de un literal aparte.
def _uso() -> int:
    """Escribe el USO generado desde la tabla y sale 2."""
    sys.stderr.write(USO.format(prog=os.path.basename(__file__)))
    return 2


def _cli_una_gestion(función):
    """Adaptador `cmd <gestion>` con salida de texto: escribe, sale 0."""
    def corre(args):
        if len(args) != 1:
            return _uso()
        sys.stdout.write(función(args[0]))
        return 0
    return corre


def _cli_rechazos_una_gestion(función):
    """Adaptador `cmd <gestion>` que devuelve (salida, n): sale 1 si n."""
    def corre(args):
        if len(args) != 1:
            return _uso()
        salida, n = función(args[0])
        sys.stdout.write(salida)
        return 1 if n else 0
    return corre


def _cli_informe_una_gestion(función):
    """Adaptador `cmd <gestion>` que devuelve (salida, destino): sale 0."""
    def corre(args):
        if len(args) != 1:
            return _uso()
        salida, _ = función(args[0])
        sys.stdout.write(salida)
        return 0
    return corre


def _cli_informe_gestiones(función):
    """Adaptador `cmd <gestion> [...]` que devuelve (salida, d): sale 0."""
    def corre(args):
        if not args:
            return _uso()
        salida, _ = función(args)
        sys.stdout.write(salida)
        return 0
    return corre


def _cli_validar(args):
    salida, rechazadas = validar(args)
    sys.stdout.write(salida)
    return 1 if rechazadas else 0


def _cli_umbrales(args):
    sys.stdout.write(umbrales(args))
    return 0


def _cli_efecto(args):
    if len(args) != 3:
        return _uso()
    salida, real = efecto(*args)
    sys.stdout.write(salida)
    return 0 if real else 1


DESPACHO = {
    "estado": _cli_una_gestion(estado),
    "preparar": _cli_una_gestion(preparar),
    "ciclo": _cli_una_gestion(ciclo),
    "recalcular": _cli_una_gestion(recalcular),
    "validar": _cli_validar,
    "efecto": _cli_efecto,
    "umbrales": _cli_umbrales,
    "validar-atipicos": _cli_rechazos_una_gestion(validar_atipicos),
    "informe-proyecto": _cli_informe_una_gestion(informe_proyecto),
    "informe-mantenedor": _cli_informe_gestiones(informe_mantenedor),
    "pmpo": _cli_una_gestion(pmpo),
    "observa": _cli_una_gestion(observa_mod.observa),
}

_USO_ARGS = {
    "estado": "<gestion>",
    "preparar": "<gestion>",
    "ciclo": "<gestion>",
    "recalcular": "<gestion>",
    "validar": "<paquete> [<paquete> ...]",
    "efecto": "<gestion> <clase|clave> <merge>",
    "umbrales": "<gestion> [<gestion> ...]",
    "validar-atipicos": "<gestion>",
    "informe-proyecto": "<gestion>",
    "informe-mantenedor": "<gestion> [<gestion> ...]",
    "pmpo": "<gestion>",
    "observa": "<gestion>",
}

USO = "".join(
    ("Uso: {prog} " if i == 0 else "     {prog} ")
    + f"{cmd} {_USO_ARGS[cmd]}\n"
    for i, cmd in enumerate(DESPACHO))


def main(argv: list[str]) -> int:
    if len(argv) < 2 or argv[0] not in DESPACHO:
        return _uso()
    try:
        return DESPACHO[argv[0]](argv[1:])
    except _EfectoSinComparar as e:
        sys.stderr.write(f"dream.py: {e}\n")
        return 2
    except ValueError as e:
        sys.stderr.write(f"dream.py: {e}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))