#!/usr/bin/env python3
"""ESTADO-NO-ES-MENSAJE: avisos de estado consultables, no mensajes.

La clase `estado` de `ruteo` no escribe en buzones ni despierta: anota aquí
una fila por clave (emisor + objeto) en `<gestion>/.sesiones/estado-avisos.jsonl`.
Reemitir la misma clave actualiza `ultimo` sin agregar fila; si la clave llevaba
más de `2 * barrido_intervalo_s` sin reemitirse, vuelve a empezar (`desde`).

`relay estado` lista solo las claves activas (reemitidas dentro de esa ventana).
Si una clave activa dura `alarma_dueno_min`, el fondo emite UN `[al-dueño]` al
buzón del asistente: informa, no pregunta, y no entra en `_decisiones_pendientes`.
El núcleo no nombra ningún puerto: llevar el aviso al teléfono lo decide
`al_dueno.instruccion` y lo ejecuta el adaptador del asistente.

Solo stdlib. La escritura es atómica: candado de archivo (flock, el mismo
mecanismo del núcleo) y sustitución por `os.replace`. Nunca tumba al emisor.
"""
from __future__ import annotations

import datetime
import fcntl
import json
import os
import re
import tempfile
import time

import umbrales

NOMBRE = "estado-avisos.jsonl"
DIR = ".sesiones"
CLASE = "estado"


def ruta(root: str) -> str:
    """`<gestion>/.sesiones/estado-avisos.jsonl` (`root` es `<gestion>/inbox`)."""
    base = os.path.abspath(root)
    if os.path.basename(base) != "inbox":
        base = os.path.join(base, "inbox")
    return os.path.join(os.path.dirname(base), DIR, NOMBRE)


def _ts(ahora) -> float:
    """Epoch segundos: acepta datetime, número o None (ahora)."""
    if ahora is None:
        return time.time()
    if isinstance(ahora, datetime.datetime):
        return ahora.timestamp()
    return float(ahora)


def objeto(texto: str, ticket: str | None = None, pr: int | None = None) -> str:
    """El objeto del aviso: PR/ticket declarado, o el texto normalizado.

    Un re-registro de la misma PR (o del mismo ticket) cae en la misma clave
    aunque el texto cambie; sin objeto declarado, el texto limpio es el objeto.
    """
    if ticket:
        return f"ticket:{ticket}"
    if pr is not None and not isinstance(pr, bool):
        return f"PR:#{pr}"
    limpio = re.sub(r"^\s*\[[^\]]+\]\s*", "", texto or "")
    limpio = re.sub(r"\s*\{clase:[a-z-]+\}\s*$", "", limpio)
    return " ".join(limpio.split()) or "(sin objeto)"


def clave(remitente: str, objeto_: str) -> str:
    """Clave única del aviso: emisor + objeto."""
    return f"{remitente}:{objeto_}"


def ventana_s() -> float:
    """Una clave está activa si se reemitió dentro de dos pasadas del fondo."""
    return 2 * umbrales.barrido_intervalo_s


def filas(root: str) -> list[dict]:
    """Todas las filas del almacén, sin candado (solo lectura, best-effort)."""
    try:
        with open(ruta(root), encoding="utf-8") as archivo:
            return [json.loads(linea) for linea in archivo if linea.strip()]
    except (OSError, UnicodeError, ValueError):
        return []


def anotar(root: str, remitente: str, texto: str, *, ticket: str | None = None,
           pr: int | None = None, ahora=None,
           desde: float | None = None) -> str:
    """Anota el aviso. Una fila por clave; `desde` es del primer envío.

    Devuelve la clave. Reemitir dentro de la ventana actualiza `ultimo` y
    `texto` sin tocar `desde`; reemitir después de la ventana reinicia el
    episodio, para que la alarma sostenida vuelva a contar desde cero.
    `desde` solo se usa al crear la fila o al reiniciar el episodio (en vez de
    `ts`): el emisor puede fechar el inicio en el hecho que originó el aviso.
    Sin `desde`, la conducta es exactamente la de siempre.
    """
    ts = _ts(ahora)
    inicio = ts if desde is None else float(desde)
    objeto_ = objeto(texto, ticket, pr)
    cl = clave(remitente, objeto_)
    destino = ruta(root)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    with open(destino + ".lock", "a") as candado:
        fcntl.flock(candado, fcntl.LOCK_EX)
        actuales = filas(root)
        encontrada = None
        for fila in actuales:
            if isinstance(fila, dict) and fila.get("clave") == cl:
                encontrada = fila
                break
        if encontrada is None:
            actuales.append({"clave": cl, "desde": inicio, "ultimo": ts,
                             "texto": " ".join((texto or "").split())})
        else:
            if ts - float(encontrada.get("ultimo", ts)) > ventana_s():
                # episodio nuevo: la alarma cuenta de nuevo desde el hecho
                encontrada["desde"] = inicio
            encontrada["ultimo"] = ts
            encontrada["texto"] = " ".join((texto or "").split())
        temporal = None
        try:
            with tempfile.NamedTemporaryFile(
                    mode="w", dir=os.path.dirname(destino), delete=False,
                    encoding="utf-8") as archivo:
                temporal = archivo.name
                for fila in actuales:
                    archivo.write(json.dumps(fila, ensure_ascii=False,
                                             sort_keys=True) + "\n")
                archivo.flush()
                os.fsync(archivo.fileno())
            os.replace(temporal, destino)
        finally:
            if temporal is not None and os.path.exists(temporal):
                os.unlink(temporal)
    return cl


def activos(root: str, ahora=None) -> list[dict]:
    """Claves reemitidas dentro de `2 * barrido_intervalo_s`; las viejas no."""
    ts = _ts(ahora)
    return [fila for fila in filas(root)
            if isinstance(fila, dict)
            and ts - float(fila.get("ultimo", 0)) <= ventana_s()]


def linea(fila: dict, ahora=None) -> str:
    """Una línea legible para `relay estado` (clave, texto y minutos)."""
    ts = _ts(ahora)
    minutos = max(0.0, (ts - float(fila.get("ultimo", ts))) / umbrales.SEG_POR_MIN)
    return (f"estado: {fila.get('clave', '?')} hace {minutos:.0f} min: "
            f"{fila.get('texto', '')}")


def _marca_alarma(cl: str, desde: float) -> str:
    """Token estable del episodio: la misma alarma no se reenvía."""
    return f"{cl} desde {desde:.0f}"


def _ya_alarmada(root: str, cl: str, desde: float, asis: str) -> bool:
    """¿Ya se envió el `[al-dueño]` de este episodio al asistente?"""
    import inbox  # diferido: inbox importa al_dueno, que importa este módulo
    marca = _marca_alarma(cl, desde)
    return any(marca in (m.text or "") for m in inbox.messages(root, asis))


def revisar_alarma(root: str, ahora=None) -> list[str]:
    """Un `[al-dueño]` por clave activa sostenida `alarma_dueno_min`.

    Se dedupe por episodio (`clave` + `desde`): mientras la clave siga activa
    no se repite; si se apaga y vuelve, `anotar` renueva `desde` y cuenta de
    nuevo. No nombra ningún puerto ni manda nada al teléfono: la instrucción
    del canal directo la da `al_dueno.instruccion` al leer el buzón.
    """
    import al_dueno  # diferido: comparte import con ruteo/inbox
    import ruteo  # diferido: ruteo importa este módulo desde `enviar`
    ts = _ts(ahora)
    asis = al_dueno.asistente(root)
    umbral_s = umbrales.alarma_dueno_min * umbrales.SEG_POR_MIN
    emitidas: list[str] = []
    for fila in activos(root, ts):
        desde = float(fila.get("desde", ts))
        if ts - desde < umbral_s:
            continue
        cl = str(fila.get("clave") or clave(fila.get("remitente", "?"),
                                            fila.get("objeto", "?")))
        if _ya_alarmada(root, cl, desde, asis):
            continue
        minutos = (ts - desde) / umbrales.SEG_POR_MIN
        ruteo.enviar(root, "al-dueno", "check",
                     f"[al-dueño] aviso de estado sostenido: {cl} hace "
                     f"{minutos:.0f} min; corre `relay estado --rol po` "
                     f"para verlo. {_marca_alarma(cl, desde)}")
        emitidas.append(cl)
    return emitidas
