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

import contextlib
import datetime
import fcntl
import json
import os
import re
import sys
import tempfile
import time

import core.thresholds as umbrales

NOMBRE = "estado-avisos.jsonl"
DIR = ".sesiones"
CLASE = "estado"
MARCA_CHECK = ".barrido-check"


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


_objeto_de_texto = objeto  # alias: el parámetro `objeto=` de `anotar` no tapa la primitiva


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
           pr: int | None = None, objeto: str | None = None, ahora=None) -> str:
    """Anota el aviso. Una fila por clave; `desde` es del primer envío.

    `objeto` declarado (por `ruteo.enviar`) tiene prioridad sobre el objeto
    derivado del texto/ticket/PR: así dos textos distintos son el mismo hecho.
    Devuelve la clave. Reemitir dentro de la ventana actualiza `ultimo` y
    `texto` sin tocar `desde`; reemitir después de la ventana reinicia el
    episodio, para que la alarma sostenida vuelva a contar desde cero.
    """
    ts = _ts(ahora)
    objeto_ = objeto if objeto is not None else _objeto_de_texto(texto, ticket, pr)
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
            actuales.append({"clave": cl, "desde": ts, "ultimo": ts,
                             "texto": " ".join((texto or "").split())})
        else:
            if ts - float(encontrada.get("ultimo", ts)) > ventana_s():
                encontrada["desde"] = ts  # episodio nuevo: la alarma cuenta de nuevo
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


# CHECK-PARADO: el reloj del check vive en un camino de eventos que ya corre.
# La cadencia la impone la marca con `kick_intervalo_s` (sin número nuevo);
# esta capa solo decide si toca y anuncia el episodio parado. `revisar_alarma`
# hace la dedup por episodio y emite el `[al-dueño]` cuando toca.


def marca_check(root: str) -> str:
    """La marca de cadencia del check, dentro del buzón."""
    return os.path.join(root, MARCA_CHECK)


def repo_de(root: str) -> str | None:
    """Repo de la app de este buzón; None si la gestión no lo registra."""
    import core.projects as proyectos  # diferido: núcleo, sin ciclo con inbox
    gestion = os.path.dirname(os.path.abspath(root))
    for entrada in proyectos.lista():
        if os.path.realpath(entrada.get("gestion") or "") == os.path.realpath(gestion):
            return entrada.get("repo") or None
    return None


def hacer_check(repo: str, root: str) -> list[str]:
    """El check con `--sin-barrido` y el archivo: una sola primitiva, sin barrido."""
    import board.archive as archivar  # diferido: archivar e inbox traen los suyos
    try:
        open(marca_check(root), "w").close()
    except OSError:
        pass
    try:
        import messaging.mailbox as inbox  # diferido: inbox importa ruteo, que importa este módulo
        inbox.main(["check", root, "--sin-barrido"])
    except (Exception, SystemExit) as exc:
        print(f"inbox check: {exc}", file=sys.stderr)
    return list(archivar.archive(repo, tables=True))


def reloj(root: str, repo: str | None = None, *, checar=None, ahora=None) -> list[str]:
    """Cadencia del check y aviso de reloj parado, desde un evento que ya corre.

    `checar` es el punto de inyección: `sweep.reloj_check` pasa su propio
    `check_y_archivar`, así no hay segunda vía de check. Sin `repo`, solo
    actúa si el buzón pertenece a una gestión con repo registrado.
    """
    import messaging.mailbox as inbox  # diferido: ver `hacer_check`
    ts = _ts(ahora)
    try:
        ultimo = os.path.getmtime(marca_check(root))
    except OSError:
        ultimo = 0.0
    if repo is None:
        repo = repo_de(root)
        if repo is None or not inbox._gestion_de(root):
            return []  # buzón de test o gestión sin repo: ni check ni aviso
    cadencia = umbrales.POR_DEFECTO["kick_intervalo_s"]
    if ultimo and ts - ultimo > 3 * cadencia:
        anotar(root, "check", "[al-dueño] reloj del check parado",
               objeto="check-parado", ahora=ts)
        with contextlib.suppress(Exception):  # VIGIA-MECANICO: el aviso al PO nunca tumba el reloj
            from messaging import vigil_alarms  # diferido: vigil_alarms reusa `repo_de`
            vigil_alarms.reloj_parado(root, ultimo)
    if ts - ultimo < cadencia:
        return []
    # SKILL-AL-DIA-TRAS-MERGE: el mismo tick del check lanza la skill como
    # consumidor propio, antes del check y best-effort (wake/kick/_barrer siguen igual).
    try:
        import core.projects as proyectos  # diferido: comparte import con `repo_de`
        proyectos.suelto("skill_al_dia", root)
    except Exception:
        pass
    if checar is None:
        # CHECK-PARADO: el evento llama sin inyección; sin esto cae en `hacer_check`
        # y se salta la única vía de check (con su marca y su costo en `costo_fondo`).
        from sweep import sweep as barrido  # diferido: sweep importa este módulo
        checar = barrido.check_y_archivar
    return checar(repo, root)


def _marca_alarma(cl: str, desde: float) -> str:
    """Token estable del episodio: la misma alarma no se reenvía."""
    return f"{cl} desde {desde:.0f}"


def _ya_alarmada(root: str, cl: str, desde: float, asis: str) -> bool:
    """¿Ya se envió el `[al-dueño]` de este episodio al asistente?"""
    import messaging.mailbox as inbox  # diferido: inbox importa al_dueno, que importa este módulo
    marca = _marca_alarma(cl, desde)
    return any(marca in (m.text or "") for m in inbox.messages(root, asis))


def revisar_alarma(root: str, ahora=None) -> list[str]:
    """Un `[al-dueño]` por clave activa sostenida `alarma_dueno_min`.

    Se dedupe por episodio (`clave` + `desde`): mientras la clave siga activa
    no se repite; si se apaga y vuelve, `anotar` renueva `desde` y cuenta de
    nuevo. No nombra ningún puerto ni manda nada al teléfono: la instrucción
    del canal directo la da `al_dueno.instruccion` al leer el buzón.
    """
    import messaging.to_owner as al_dueno  # diferido: comparte import con ruteo/inbox
    import messaging.routing as ruteo  # diferido: ruteo importa este módulo desde `enviar`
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
