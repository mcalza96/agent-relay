#!/usr/bin/env python3
"""Política de plazo duro del tick y de lectura JSON acotada (TICK-PLAZO).

Vive en el núcleo (`scripts/`), no en un adapter. `lanzar` aporta las dos
acciones que dependen de él —avisar en tick.log y tomar el flock de siempre—
y aquí solo se decide el relevo por vencimiento. El reloj (`ahora`), el pid
(`yo`), la prueba de vida y la señal de corte se inyectan: el relevo se prueba
sin esperas reales ni procesos.
"""
from __future__ import annotations

import json
import os
import tempfile
import time

from pid_vivo import pid_vivo

TICK_PLAZO = ".tick.plazo"


def _tick_plazo_s() -> float:
    import umbrales  # noqa: E402  (perezoso: mismo patrón que en `lanzar`)
    return umbrales.tick_plazo_s


def _tick_json_max_bytes() -> int:
    import umbrales  # noqa: E402
    return umbrales.tick_json_max_bytes


def _json_acotado(texto):
    """Parsea JSON solo si el texto cabe en el tope; si no, None sin parsear."""
    if not isinstance(texto, (str, bytes)) or len(texto) > _tick_json_max_bytes():
        return None
    try:
        return json.loads(texto)
    except (ValueError, TypeError):
        return None


def _leer_log_acotado(path: str) -> list[dict]:
    """Últimas entradas del log, leyendo como máximo la cola de `tope` bytes.

    Solo importan las sesiones recientes (el centinela de avisos deduplica por
    sid), así que recortar por la cola no pierde nada operativo y sí acota el
    bucle de `json.loads` que alimentaba el incidente. La primera línea del
    trozo puede venir partida: se descarta; una línea mayor que el tope se
    salta entera, no se parsea.
    """
    tope = _tick_json_max_bytes()
    try:
        with open(path, "rb") as f:
            f.seek(0, os.SEEK_END)
            tam = f.tell()
            f.seek(max(0, tam - tope))
            crudo = f.read()
    except OSError:
        return []
    lineas = crudo.splitlines()
    if tam > tope and lineas:
        lineas = lineas[1:]
    out = []
    for linea in lineas:
        if not linea.strip() or len(linea) > tope:
            continue
        datos = _json_acotado(linea)
        if isinstance(datos, dict):
            out.append(datos)
    return out


def _ruta_arriendo(root: str) -> str:
    return os.path.join(root, ".lanzar", TICK_PLAZO)


def _leer_arriendo(root: str) -> dict | None:
    """El arriendo actual, o None si falta, está corrupto o es de otra versión."""
    try:
        with open(_ruta_arriendo(root), encoding="utf-8") as f:
            datos = json.load(f)
    except (OSError, ValueError):
        return None
    if (not isinstance(datos, dict) or not isinstance(datos.get("pid"), int)
            or not isinstance(datos.get("fin"), (int, float))):
        return None
    return datos


def _escribir_arriendo(root: str, yo: int, inicio: float, fin: float) -> None:
    """tmp + replace: el arriendo nunca queda a medias (como el estado del fondo)."""
    path = _ruta_arriendo(root)
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".tick-plazo-")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(json.dumps({"pid": yo, "inicio": inicio, "fin": fin}).encode())
        os.replace(tmp, path)
    finally:
        try:
            os.remove(tmp)
        except OSError:
            pass


def borrar_arriendo(root: str, yo: int, fin: float) -> None:
    """Suelta solo el arriendo propio: tras un relevo no borra el del que viene."""
    actual = _leer_arriendo(root)
    if actual is None or actual.get("pid") != yo or actual.get("fin") != fin:
        return
    try:
        os.remove(_ruta_arriendo(root))
    except OSError:
        pass


def _matar(pid: int) -> None:
    """Corta al tick vencido (best-effort): suelta el flock que aún retiene."""
    import signal  # noqa: E402
    try:
        os.kill(pid, signal.SIGTERM)
    except (OSError, ValueError):
        pass


def adquirir_tick(root: str, *, avisar, tomar_flock=None, ahora: float | None = None,
                  yo: int | None = None, plazo_s: float | None = None,
                  es_vivo=pid_vivo, matar=_matar):
    """Arriendo del tick: (fin, guarda) si corre, None si otro tick vigente corre.

    `avisar` es el `_tick_skip` del núcleo y `tomar_flock` su `_try_flock`: la
    política no escribe el log ni abre candados por su cuenta. Con arriendo
    vigente se omite como siempre; con arriendo vencido (o dueño muerto) se
    escribe la causa, se corta al dueño y ESTE tick corre aunque el proceso
    colgado siga teniendo el flock. Sin arriendo (estado anterior al fix) se
    respeta el flock, igual que hasta hoy.
    """
    ahora = time.time() if ahora is None else ahora
    yo = os.getpid() if yo is None else yo
    plazo = _tick_plazo_s() if plazo_s is None else plazo_s
    os.makedirs(os.path.join(root, ".lanzar"), exist_ok=True)
    actual = _leer_arriendo(root)
    guard = None
    if actual is not None:
        vencido = ahora >= actual["fin"]
        vivo = es_vivo(actual["pid"])
        if not vencido and vivo:
            avisar("otro tick en curso")
            return None
        causa = "plazo vencido" if vencido else "dueño muerto"
        avisar(f"tick anterior {causa} (fin {actual['fin']:.0f}, "
               f"pid {actual['pid']}): se corta y continúa")
        if vivo and actual["pid"] != yo:
            matar(actual["pid"])
    else:
        guard = tomar_flock() if tomar_flock is not None else None
        if guard is None:
            avisar("otro tick en curso")
            return None
    fin = ahora + plazo
    try:
        _escribir_arriendo(root, yo, ahora, fin)
    except OSError:
        pass  # disponibilidad manda: el tick corre aunque no persista el arriendo
    return fin, guard
