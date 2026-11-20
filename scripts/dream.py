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
import umbrales as umbrales_mod

DIR = ".sesiones"
DREAM = "dream"
CURSOR = "cursor.json"
METRICAS = "metricas.jsonl"
GATES = "gates.jsonl"
PROPUESTOS = "umbrales-propuestos.json"
ESQUEMA_PAQUETE = 2
USO = ("Uso: {prog} {{estado|preparar}} <gestion>\n"
       "     {prog} recalcular <gestion>\n"
       "     {prog} validar <paquete> [<paquete> ...]\n"
       "     {prog} efecto <gestion> <clase|clave> <merge>\n"
       "     {prog} umbrales <gestion> [<gestion> ...]\n"
       "     {prog} validar-atipicos <gestion>\n"
       "     {prog} informe-proyecto <gestion>\n"
       "     {prog} informe-mantenedor <gestion> [<gestion> ...]\n"
       "     {prog} observa <gestion>\n")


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
    """Duraciones de gates sanos: filas de gates.jsonl con resultado ok."""
    durs = []
    for fila in filas:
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
    """Filas de `gates.jsonl` en [desde, hasta] sobre el p90 vigente o tope.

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
    for fila in _filas_jsonl(gestion, GATES):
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


# OBSERVA § (dueño, ticket OBSERVA): `dream.py observa <gestion>` calcula los
# indicadores de `observabilidad/MECANISMOS.md` desde los logs que ya
# existen. Solo mide: sin umbrales ni avisos. Un mecanismo sin fuente sale
# CIEGO con el nombre del log que falta. Los parsers de cada log viven acá
# (el de `.bloqueos.log` se reutiliza desde `firmas`, punto único).
_SOLO_LECTURA = re.compile(r"^\s*(grep|ls)\b")
_ESCAPE_RE = re.compile(r"fix|revert|corrige", re.IGNORECASE)
_PR_RE = re.compile(r"(?:pull request\s+)?#(\d+)", re.IGNORECASE)
_ZOMBIS_RE = re.compile(r"zombis\s*=\s*(\d+)", re.IGNORECASE)
_DIA_RE = re.compile(r"(\d{4}-\d{2}-\d{2})")


def _leer_log(path: str) -> str | None:
    """Texto del log o None si no existe (el mecanismo sale ciego)."""
    try:
        with open(path, encoding="utf-8") as f:
            return f.read()
    except OSError:
        return None


def _dia(ts: str) -> str:
    """AAAA-MM-DD del sello o 'sin-fecha' (nunca inventa fecha)."""
    dt = _parse_iso(ts) if isinstance(ts, str) else None
    if dt is not None:
        return dt.date().isoformat()
    m = _DIA_RE.search(ts or "")
    return m.group(1) if m else "sin-fecha"


def _linea_dia(linea: str) -> str:
    """Día del primer token (`fecha sid ...`); las líneas rotas no aportan."""
    partes = linea.split(None, 1)
    return _dia(partes[0]) if partes else "sin-fecha"


def observa_bloqueos(texto: str | None) -> dict | None:
    """Bloqueos por día y regla desde `.bloqueos.log` (None = ausente).

    Parser punto único (`firmas._linea_bloqueo`): `fecha sid "cmd" regla`.
    `solo_lectura` = segundo-plano sobre `grep`/`ls`; `inbox_py` = sobre
    `inbox.py` (candidatos a falso positivo de la fila 1 del catálogo).
    """
    if texto is None:
        return None
    por_dia: dict[str, dict] = {}
    por_regla: dict[str, int] = {}
    segundo = solo = inbox_py = noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        if linea.rstrip().endswith("segundo-plano"):
            # Líneas pre-DREAM-F7 con `"` sin escapar (p. ej. `grep "import …"`):
            # `firmas` las corta mal; la cola manda (el guard no agrega
            # detalle a esta regla).
            parsed = firmas._linea_bloqueo(linea)
            cmd = parsed[1] if parsed else ""
            regla = "segundo-plano"
        else:
            parsed = firmas._linea_bloqueo(linea)
            if parsed is None:
                # Línea vieja que ni siquiera parsea: la cola manda si
                # nombra una regla del catálogo (`…"" pkill-bloqueado`).
                cola = linea.rpartition('"')[2].split()
                if cola and cola[0] in firmas.REGLAS_GUARD:
                    cmd, regla = "", cola[0]
                else:
                    noparse += 1
                    continue
            else:
                _, cmd, regla = parsed
                if regla not in firmas.REGLAS_GUARD:
                    # Misma clase de línea vieja con otra regla: la cola
                    # manda si nombra una regla del catálogo.
                    cola = linea.rpartition('"')[2].split()
                    if cola and cola[0] in firmas.REGLAS_GUARD:
                        regla = cola[0]
                        cmd = ""
        dia = _linea_dia(linea)
        d = por_dia.setdefault(dia, {"bloqueos": 0, "segundo_plano": 0})
        d["bloqueos"] += 1
        por_regla[regla] = por_regla.get(regla, 0) + 1
        if regla == "segundo-plano":
            segundo += 1
            d["segundo_plano"] += 1
            if _SOLO_LECTURA.match(cmd or ""):
                solo += 1
            if "inbox.py" in (cmd or ""):
                inbox_py += 1
    return {"segundo_plano": segundo, "por_dia": por_dia,
            "por_regla": por_regla, "solo_lectura": solo,
            "inbox_read": inbox_py, "no_parsean": noparse}


def observa_gates(filas: list[dict]) -> dict:
    """Gates desde `gates.jsonl`: volumen, duración, rojos, cola y avisos."""
    durs = sorted(f.get("duracion_s") for f in filas
                  if isinstance(f.get("duracion_s"), (int, float))
                  and not isinstance(f.get("duracion_s"), bool))
    cola = [f for f in filas if f.get("pr") is None]
    cola_durs = sorted(f.get("duracion_s") for f in cola
                       if isinstance(f.get("duracion_s"), (int, float))
                       and not isinstance(f.get("duracion_s"), bool))
    por_dia: dict[str, int] = {}
    for f in filas:
        por_dia[_dia(f.get("inicio"))] = por_dia.get(_dia(f.get("inicio")), 0) + 1
    sin_rep = sum(1 for f in filas if isinstance(f.get("avisos"), list)
                  and any("sin reporte" in str(a) for a in f["avisos"]))
    return {"n": len(filas),
            "ok": sum(1 for f in filas if f.get("resultado") == "ok"),
            "rojos": sum(1 for f in filas if f.get("resultado") != "ok"),
            "mediana_s": statistics.median(durs) if durs else None,
            "max_s": max(durs) if durs else None,
            "cola_n": len(cola),
            "cola_rojos": sum(1 for f in cola if f.get("resultado") != "ok"),
            "cola_mediana_s": (statistics.median(cola_durs)
                               if cola_durs else None),
            "sin_reporte": sin_rep, "por_dia": por_dia}


def observa_ticks(texto: str | None) -> dict | None:
    """Ticks omitidos por día desde `.lanzar/tick.log` (None = ausente)."""
    if texto is None:
        return None
    por_dia: dict[str, int] = {}
    sellos = []
    noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        dia = _linea_dia(linea)
        if dia == "sin-fecha":
            noparse += 1
            continue
        por_dia[dia] = por_dia.get(dia, 0) + 1
        dt = _parse_iso(linea.split(None, 1)[0])
        if dt is not None:
            sellos.append(_consciente(dt))
    total = sum(por_dia.values())
    ritmo = None
    if len(sellos) >= 2:
        minutos = (max(sellos) - min(sellos)).total_seconds() / 60
        ritmo = total / minutos if minutos > 0 else None
    return {"omitidos": total, "por_dia": por_dia,
            "por_minuto": ritmo, "no_parsean": noparse}


def observa_wakes(texto: str | None) -> dict | None:
    """`.wakes.log`: despertares (`woke … for`) más otras líneas de actividad.

    `wakes` = solo despertares reales; `lineas` = todo lo bien formado
    (reap, skipped, borrado también ocupan el log); el resto no parsea.
    """
    if texto is None:
        return None
    por_dia: dict[str, int] = {}
    por_buzon: dict[str, int] = {}
    otras: dict[str, int] = {}
    mensajes = noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        partes = linea.split()
        if len(partes) < 4:
            noparse += 1
            continue
        if not (len(partes) >= 8 and partes[4] == "woke"
                and partes[6] == "for"):
            tipo = (f"{partes[3]}/{partes[4]}" if len(partes) >= 5
                    else partes[3])
            otras[tipo] = otras.get(tipo, 0) + 1
            continue
        dia = _dia(" ".join(partes[:3]))
        por_dia[dia] = por_dia.get(dia, 0) + 1
        por_buzon[partes[3]] = por_buzon.get(partes[3], 0) + 1
        mensajes += len(partes[7:])
    lineas = sum(por_dia.values()) + sum(otras.values())
    return {"wakes": sum(por_dia.values()), "lineas": lineas,
            "por_dia": por_dia, "por_buzon": por_buzon,
            "otras": otras, "mensajes": mensajes, "no_parsean": noparse}


def observa_wake_bloqueos(texto: str | None) -> dict | None:
    """`buzon ticket` por línea desde `.wake-bloqueos.log`."""
    if texto is None:
        return None
    por_buzon: dict[str, int] = {}
    noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        partes = linea.split()
        if len(partes) < 2:
            noparse += 1
            continue
        por_buzon[partes[0]] = por_buzon.get(partes[0], 0) + 1
    return {"total": sum(por_buzon.values()), "por_buzon": por_buzon,
            "no_parsean": noparse}


def _latencias_buzon(mensajes, fmt: str) -> list[float]:
    """Segundos de enviado a leído (sin-leer e inválidos fuera, piso 0)."""
    out = []
    for m in mensajes:
        if m.unread:
            continue
        try:
            env = datetime.datetime.strptime(m.sent, fmt)
            lei = datetime.datetime.strptime(m.read, fmt)
        except ValueError:
            continue
        out.append(max(0.0, (lei - env).total_seconds()))
    return out


def observa_ack(gestion: str) -> dict:
    """Latencia de envío a ack por buzón (buzón vivo + archivo).

    Reutiliza `inbox.parse` y `ARCHIVED` (punto único del formato del
    buzón). Sin buzones = {} (el mecanismo sale ciego en `observa`).
    """
    import inbox as inbox_mod
    raiz = os.path.join(gestion, "inbox")
    if not os.path.isdir(raiz):
        return {}
    grupos: dict[str, list] = {}
    for pm in inbox_mod.mailboxes(raiz):
        grupos.setdefault(pm, []).extend(
            inbox_mod.messages(raiz, pm))
    try:
        archivados = glob.glob(os.path.join(raiz, "archivo", "*.md"))
    except OSError:
        archivados = []
    for path in sorted(archivados):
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
    out = {}
    for buzon in sorted(grupos):
        lats = sorted(_latencias_buzon(grupos[buzon], inbox_mod.FMT))
        if lats:
            out[buzon] = {"n": len(lats),
                          "mediana_s": statistics.median(lats),
                          "p90_s": _p90(lats)}
    return out


def observa_zombis(texto: str | None) -> dict | None:
    """Máximo de zombis por día desde `.zombis-pty.log` (None = ausente).

    Formato mínimo propuesto: `<stamp> zombis=<n> [reinicio …]`.
    """
    if texto is None:
        return None
    max_dia: dict[str, int] = {}
    reinicios = total = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        m = _ZOMBIS_RE.search(linea)
        if m is None:
            continue
        total += 1
        dia = _linea_dia(linea)
        max_dia[dia] = max(int(m.group(1)), max_dia.get(dia, 0))
        if "reinicio" in linea.lower():
            reinicios += 1
    return {"max_dia": max_dia, "reinicios": reinicios, "total": total}


def observa_vigilante(texto: str | None) -> dict | None:
    """Destrabes e interrupciones desde `.vigilante-turnos.log`.

    Formato mínimo propuesto: `<stamp> destrabe|interrupcion …`.
    """
    if texto is None:
        return None
    por_dia: dict[str, int] = {}
    destrabes = interrupciones = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        bajo = linea.lower()
        if "destrabe" in bajo:
            destrabes += 1
        elif "interrupcion" in bajo or "interrupción" in bajo:
            interrupciones += 1
        else:
            continue
        dia = _linea_dia(linea)
        por_dia[dia] = por_dia.get(dia, 0) + 1
    return {"destrabes": destrabes, "interrupciones": interrupciones,
            "por_dia": por_dia}


def observa_entregas(gestion: str) -> dict:
    """Recibos `inbox/.lanzar/*.delivery`: estado y despliegue (fila 27)."""
    por_status: dict[str, int] = {}
    por_despliegue: dict[str, int] = {}
    con_pr = noparse = 0
    recibos = sorted(glob.glob(os.path.join(
        gestion, "inbox", ".lanzar", "*.delivery")))
    for path in recibos:
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (ValueError, OSError):
            noparse += 1
            continue
        if not isinstance(datos, dict):
            noparse += 1
            continue
        por_status[str(datos.get("status"))] = (
            por_status.get(str(datos.get("status")), 0) + 1)
        desp = datos.get("despliegue")
        estado = desp.get("estado") if isinstance(desp, dict) else None
        por_despliegue[str(estado)] = por_despliegue.get(str(estado), 0) + 1
        if datos.get("pr") is not None:
            con_pr += 1
    return {"total": len(recibos) - noparse, "por_status": por_status,
            "por_despliegue": por_despliegue, "con_pr": con_pr,
            "sin_desplegar": por_despliegue.get("sin_estado", 0),
            "no_parsean": noparse}


def _mencion_pr(texto: str | None) -> int | None:
    m = _PR_RE.search(texto or "")
    return int(m.group(1)) if m else None


def _origen_por_blame(repo: str, sha: str, archivos: list[str]) -> int | None:
    """PR que introdujo el bug: blame del padre sobre las líneas que el fix
    quita (`git blame -L` por hunk borrado); el origen más repetido manda.
    Sin líneas quitadas o sin mención en el origen = None (sin atribuir)."""
    from collections import Counter
    origenes: Counter = Counter()
    for archivo in archivos:
        try:
            r = subprocess.run(
                ["git", "show", "-U0", "--format=", sha, "--", archivo],
                cwd=repo, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode != 0:
            continue
        for linea in r.stdout.splitlines():
            if not linea.startswith("@@ "):
                continue
            m = re.match(r"@@ -(\d+)(?:,(\d+))?", linea)
            if not m or int(m.group(2) or "1") <= 0:
                continue
            ini, n = int(m.group(1)), int(m.group(2) or "1")
            try:
                b = subprocess.run(
                    ["git", "blame", "-L", f"{ini},+{n}", f"{sha}^",
                     "--", archivo],
                    cwd=repo, capture_output=True, text=True, timeout=60)
            except (OSError, subprocess.SubprocessError):
                continue
            if b.returncode != 0:
                continue
            for bl in b.stdout.splitlines():
                h = bl.split(" ", 1)[0].lstrip("^")
                if re.fullmatch(r"[0-9a-f]{7,40}", h) and not h.startswith(sha):
                    origenes[h] += 1
    for origen, _ in origenes.most_common():
        try:
            r = subprocess.run(
                ["git", "log", "-1", "--format=%s", origen],
                cwd=repo, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0 and r.stdout.strip() != sha:
            pr = _mencion_pr(r.stdout)
            if pr is not None:
                return pr
    return None


def observa_escapes(repo: str, dias: int = 7) -> list[dict]:
    """Fix/revert sobre código mergeado (fila 20): `git log` de `dias` días.

    Atribuye por mención `#N` en el mensaje o por blame de las líneas que
    el fix quita; lo demás sale «sin atribuir», sin adivinar.
    """
    r = subprocess.run(
        ["git", "log", f"--since={dias} days ago",
         "--format=%H%x00%s%x00%cI"], cwd=repo,
        capture_output=True, text=True, timeout=120)
    if r.returncode != 0:
        raise ValueError(f"sin git log en {repo}: {r.stderr.strip()[:120]}")
    fijos = []
    for linea in r.stdout.splitlines():
        partes = linea.split("\x00")
        if len(partes) != 3:
            continue
        sha, titulo, _ = partes
        if not _ESCAPE_RE.search(titulo):
            continue
        pr = _mencion_pr(titulo)
        if pr is None:
            try:
                fr = subprocess.run(
                    ["git", "show", "--format=", "--name-only", sha],
                    cwd=repo, capture_output=True, text=True, timeout=60)
            except (OSError, subprocess.SubprocessError):
                fr = None
            archivos = ([a for a in (fr.stdout.splitlines() if fr
                                     and fr.returncode == 0 else [])
                         if a.strip()]
                        if fr is not None else [])
            pr = _origen_por_blame(repo, sha, archivos)
        fijos.append({"sha": sha, "titulo": titulo,
                      "pr": pr if pr is not None else "sin atribuir"})
    return fijos


def _ciego(num: int, nombre: str, falta: str, registro: str) -> str:
    return (f"{num} {nombre}: CIEGO (falta {falta}; registro mínimo: "
            f"{registro})")


def _por_dia(por_dia: dict) -> str:
    return ", ".join(f"{d}: {por_dia[d]}" for d in sorted(por_dia))


def observa(gestion: str) -> str:
    """Tabla de mecanismos con fuente + ciegos (solo mide, sale 0)."""
    if not os.path.isdir(gestion):
        raise ValueError(f"sin gestión: {gestion}")
    bloq = observa_bloqueos(_leer_log(
        os.path.join(gestion, "inbox", ".bloqueos.log")))
    gates = observa_gates(_filas_jsonl(gestion, GATES))
    ticks = observa_ticks(_leer_log(
        os.path.join(gestion, "inbox", ".lanzar", "tick.log")))
    wakes = observa_wakes(_leer_log(
        os.path.join(gestion, "inbox", ".wakes.log")))
    wbloq = observa_wake_bloqueos(_leer_log(
        os.path.join(gestion, "inbox", ".wake-bloqueos.log")))
    zombis = observa_zombis(_leer_log(
        os.path.join(gestion, ".zombis-pty.log")))
    vig = observa_vigilante(_leer_log(
        os.path.join(gestion, ".vigilante-turnos.log")))
    try:
        ack = observa_ack(gestion)
    except (ValueError, OSError):
        ack = {}
    entregas = observa_entregas(gestion)
    try:
        escapes = observa_escapes(_repo_dream())
    except (ValueError, OSError, subprocess.SubprocessError):
        escapes = None
    L = [f"observa: {gestion}"]
    if bloq is None:
        L.append(_ciego(1, "segundo-plano", "inbox/.bloqueos.log",
                        "el guard ya escribe `fecha sid \"cmd\" regla`"))
    else:
        L.append(f"1 segundo-plano: bloqueos={bloq['segundo_plano']} "
                 f"({_por_dia({d: v['segundo_plano'] for d, v in bloq['por_dia'].items()})}); "
                 f"solo-lectura={bloq['solo_lectura']} "
                 f"inbox.py={bloq['inbox_read']} (candidatos a falso positivo)")
    if bloq is None:
        L.append(_ciego(2, "guard-otras-reglas", "inbox/.bloqueos.log",
                        "el guard ya escribe `fecha sid \"cmd\" regla`"))
    else:
        reglas = ", ".join(f"{r}={bloq['por_regla'][r]}"
                            for r in sorted(bloq["por_regla"])
                            if r != "segundo-plano") or "-"
        L.append(f"2 guard-otras-reglas: {reglas}; "
                 f"no-parsean={bloq['no_parsean']}")
    L.append(f"3 gate: gates={gates['n']} mediana_s={gates['mediana_s']} "
             f"max_s={gates['max_s']} rojos={gates['rojos']}; cache: CIEGO "
             f"(falta registro de aciertos en mergear/cerrar; registro "
             f"mínimo: fila en gates.jsonl con etapa=gate y cache=hit|miss)")
    L.append(_ciego(4, "candado",
                    "duración de launch_lock",
                    "línea por toma y suelta en .lanzar/candado.log: "
                    "`<stamp> toma|suelta <pedido>`"))
    if ticks is None:
        L.append(_ciego(5, "tick", "inbox/.lanzar/tick.log",
                        "el lanzador ya escribe `tick omitido …`"))
    else:
        ritmo = (f"{ticks['por_minuto']:.2f}/min"
                 if ticks["por_minuto"] is not None else "s/d")
        L.append(f"5 tick: omitidos={ticks['omitidos']} "
                 f"({_por_dia(ticks['por_dia'])}); ritmo={ritmo}")
    if vig is None:
        L.append(_ciego(6, "vigilante", ".vigilante-turnos.log",
                        "`<stamp> destrabe|interrupcion <sesion> "
                        "<ticket|motivo>` (una línea por evento)"))
    else:
        L.append(f"6 vigilante: destrabes={vig['destrabes']} "
                 f"interrupciones={vig['interrupciones']} "
                 f"({_por_dia(vig['por_dia'])})")
    L.append(_ciego(7, "reap-sweep", "log propio de reap/sweep/borrado",
                    "`<stamp> reap|sweep|borro <sesion>` "
                    "(una línea por evento)"))
    if zombis is None:
        L.append(_ciego(8, "zombis", ".zombis-pty.log",
                        "`<stamp> zombis=<n> [reinicio …]` "
                        "(una línea por medición)"))
    else:
        L.append(f"8 zombis: max={_por_dia(zombis['max_dia'])} "
                 f"reinicios={zombis['reinicios']}")
    if wakes is None:
        L.append(_ciego(9, "wake", "inbox/.wakes.log",
                        "despertar_nucleo ya escribe `<stamp> <buzon> woke …`"))
    else:
        por_buz = ", ".join(f"{b}={wakes['por_buzon'][b]}"
                            for b in sorted(wakes["por_buzon"])) or "-"
        otras = ", ".join(f"{t}={wakes['otras'][t]}"
                          for t in sorted(wakes["otras"])) or "-"
        lat = ", ".join(f"{b}={ack[b]['mediana_s']:.0f}s"
                        for b in sorted(ack)) or "s/d"
        L.append(f"9 wake: wakes={wakes['wakes']} lineas={wakes['lineas']} "
                 f"({_por_dia(wakes['por_dia'])}); por-buzon: {por_buz}; "
                 f"otras: {otras}; "
                 f"bloqueados={(wbloq['total'] if wbloq else 0)}; "
                 f"ack-mediana-s: {lat}")
    L.append(_ciego(10, "buzon-relay", "registro de despertares del mod",
                    "`<stamp> desperto <buzon>` en .buzon-relay.log "
                    "(una línea por despertar)"))
    if gates["cola_n"]:
        L.append(f"11 merge-cola: colas(pr nulo)={gates['cola_n']} "
                 f"mediana_s={gates['cola_mediana_s']}; "
                 f"suites-por-PR: CIEGO (falta etapa en gates.jsonl; "
                 f"espera MERGE-ETAPAS)")
    else:
        L.append(_ciego(11, "merge-cola",
                        "filas etapa de mergear en gates.jsonl",
                        "MERGE-ETAPAS: campo etapa (espera PR 128)"))
    L.append(f"12 politica-tests: gates-sin-reporte={gates['sin_reporte']} "
             f"de {gates['n']}")
    L.append(f"13 sin-question: "
             f"question={(bloq['por_regla'].get('question', 0) if bloq else 0)} "
             f"en {(len(bloq['por_dia']) if bloq else 0)} días")
    L.append(_ciego(14, "candados-neto", "log de rechazos de mergear",
                    "fila en gates.jsonl con etapa=mergear y "
                    "rechazo=candados (más motivo si --candados-ok)"))
    L.append(_ciego(15, "rojo-sin-fix", "log de rechazos de mergear",
                    "fila en gates.jsonl con etapa=mergear y "
                    "rechazo=sin-rojo (más motivo si --sin-rojo)"))
    L.append(f"16 cola-rojos: rojos-cola={gates['cola_rojos']} "
             f"de {gates['cola_n']} colas (pr nulo)")
    L.append(_ciego(17, "gate-rapido", "implementación (pendiente)",
                    "filas en gates.jsonl con etapa cuando exista"))
    if gates["mediana_s"] is None:
        L.append(_ciego(18, "suite", "gates.jsonl",
                        "el gate ya escribe duracion_s por fila"))
    else:
        L.append(f"18 suite: mediana_s={gates['mediana_s']} "
                 f"max_s={gates['max_s']}; flaky: CIEGO (las filas no traen "
                 f"el SHA del árbol; registro mínimo: campo arbol=<sha> "
                 f"por fila en gates.jsonl)")
    L.append(_ciego(19, "pre-push", "log del hook",
                    "una línea por push rechazado en .pre-push.log: "
                    "`<stamp> rechazo <repo> <motivo>`"))
    if escapes is None:
        L.append(_ciego(20, "escapes", "git legible del repo",
                        "git log del repo que contiene a dream.py"))
    else:
        sin_atr = sorted(f["sha"][:12] for f in escapes
                         if f["pr"] == "sin atribuir")
        con_pr = sum(1 for f in escapes if f["pr"] != "sin atribuir")
        L.append(f"20 escapes: fixes={len(escapes)} (7 días) "
                 f"atribuidos={con_pr} sin-atribuir={sin_atr}")
    L.append(_ciego(21, "pr-vida", "gh con red (sin red en este entorno)",
                    "`gh pr list --state merged` por semana"))
    L.append(_ciego(22, "merge-al-dia",
                    "filas etapa de mergear en gates.jsonl",
                    "MERGE-ETAPAS: campo etapa (espera PR 128)"))
    L.append(_ciego(23, "conflictos",
                    "filas etapa con resultado conflicto",
                    "MERGE-ETAPAS: campo etapa (espera PR 128)"))
    for num, nombre in ((24, "head-exacto"), (25, "cola-en-curso"),
                        (26, "tope-merge")):
        L.append(_ciego(num, nombre,
                        "fila por resultado de mergear en gates.jsonl",
                        "etapa=mergear con motivo (la define MERGE-ETAPAS); "
                        "si la fila trae el motivo no hace falta otro log"))
    L.append(f"27 cierre: recibos={entregas['total']} "
             f"status={entregas['por_status'] or '-'} "
             f"despliegue={entregas['por_despliegue'] or '-'} "
             f"con-pr={entregas['con_pr']}")
    return "\n".join(L) + "\n"


def main_observa(argv: list[str]) -> int:
    """`observa <gestion>`: escribe la tabla y sale 0 (puro medir)."""
    if len(argv) != 1:
        raise ValueError("observa necesita una gestión")
    sys.stdout.write(observa(argv[0]))
    return 0


def main(argv: list[str]) -> int:
    prog = os.path.basename(__file__)
    if (len(argv) < 2
            or argv[0] not in ("estado", "preparar", "recalcular", "validar",
                               "efecto", "umbrales", "validar-atipicos",
                               "informe-proyecto", "informe-mantenedor",
                               "observa")):
        sys.stderr.write(USO.format(prog=prog))
        return 2
    if argv[0] in ("estado", "preparar", "recalcular", "validar-atipicos",
                   "informe-proyecto", "observa") and len(argv) != 2:
        sys.stderr.write(USO.format(prog=prog))
        return 2
    if argv[0] == "efecto" and len(argv) != 4:
        sys.stderr.write(USO.format(prog=prog))
        return 2
    if argv[0] == "informe-mantenedor" and len(argv) < 2:
        sys.stderr.write(USO.format(prog=prog))
        return 2
    try:
        if argv[0] == "validar":
            salida, rechazadas = validar(argv[1:])
            sys.stdout.write(salida)
            return 1 if rechazadas else 0
        if argv[0] == "efecto":
            salida, real = efecto(argv[1], argv[2], argv[3])
            sys.stdout.write(salida)
            return 0 if real else 1
        if argv[0] == "recalcular":
            sys.stdout.write(recalcular(argv[1]))
        elif argv[0] == "umbrales":
            sys.stdout.write(umbrales(argv[1:]))
        elif argv[0] == "validar-atipicos":
            salida, rechazadas = validar_atipicos(argv[1])
            sys.stdout.write(salida)
            return 1 if rechazadas else 0
        elif argv[0] == "informe-proyecto":
            salida, _ = informe_proyecto(argv[1])
            sys.stdout.write(salida)
        elif argv[0] == "observa":
            return main_observa(argv[1:])
        elif argv[0] == "informe-mantenedor":
            salida, _ = informe_mantenedor(argv[1:])
            sys.stdout.write(salida)
        else:
            sys.stdout.write(estado(argv[1]) if argv[0] == "estado"
                             else preparar(argv[1]))
    except _EfectoSinComparar as e:
        sys.stderr.write(f"dream.py: {e}\n")
        return 2
    except ValueError as e:
        sys.stderr.write(f"dream.py: {e}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))