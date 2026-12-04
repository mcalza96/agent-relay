#!/usr/bin/env python3
"""CAZA-BUGS-MUSE: delta del día -> sesión efímera -> [bloqueo] por hallazgo.

No hay reloj ni marca nuevos: la marca es la del check (`state_notices`), los
offsets y los ids del día viven en un solo archivo de `.sesiones/`, y la dedup
la remata `ruteo.enviar(hecho=, objeto=, head=)`. El modelo solo lee y escribe
su JSON; el código decide qué se avisa. Sin delta no se lanza ni se escribe.
"""
from __future__ import annotations

import datetime
import glob
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path

import core.roles as roles
import messaging.routing as ruteo
import core.thresholds as umbrales
from core import records as _records

# RUST-32: check-mark path retired with state_notices.
MARCA_CHECK = ".barrido-check"


def _repo_de(root: str) -> str | None:
    """Repo registered for this mailbox; None when the gestion has none."""
    import core.projects as proyectos
    gestion = os.path.dirname(os.path.abspath(root))
    for entrada in proyectos.lista():
        try:
            if os.path.realpath(entrada.get("gestion") or "") == os.path.realpath(gestion):
                return entrada.get("repo") or None
        except (OSError, ValueError):
            continue
    return None

CAZA = "caza"
ARCHIVO_DIA = "caza-{dia}.json"
SALIDA = ".caza"
ROJOS = ("rojo", "error", "interrumpido", "interrumpida", "failed", "fallo")
CAMPOS = ("clave", "sintoma", "evidencia_literal", "causa_probable", "nuevo_o_repetido")


def dia_de(ahora=None) -> str:
    """Día calendario de la zona local; `ahora` admite datetime, número o None."""
    if ahora is None:
        return datetime.datetime.now().astimezone().strftime("%Y-%m-%d")
    if isinstance(ahora, datetime.datetime):
        return ahora.astimezone().strftime("%Y-%m-%d")
    return datetime.datetime.fromtimestamp(float(ahora)).astimezone().strftime("%Y-%m-%d")


def ruta_dia(gestion: str, ahora=None) -> str:
    return os.path.join(gestion, ".sesiones", ARCHIVO_DIA.format(dia=dia_de(ahora)))


def estado_dia(gestion: str, ahora=None) -> dict:
    """Un archivo por día: ids de sesión y offsets por archivo, sin marca de reloj."""
    try:
        datos = json.loads(Path(ruta_dia(gestion, ahora)).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {"sesiones": [], "offsets": {}}
    if not isinstance(datos, dict):
        return {"sesiones": [], "offsets": {}}
    sesiones = datos.get("sesiones")
    offsets = datos.get("offsets")
    return {"sesiones": [s for s in sesiones if isinstance(s, str)] if isinstance(sesiones, list) else [],
            "offsets": {k: v for k, v in offsets.items() if isinstance(v, int)}
            if isinstance(offsets, dict) else {}}


def guardar_dia(gestion: str, estado: dict, ahora=None) -> None:
    ruta = ruta_dia(gestion, ahora)
    os.makedirs(os.path.dirname(ruta), exist_ok=True)
    Path(ruta).write_text(json.dumps(estado, ensure_ascii=False, sort_keys=True) + "\n",
                          encoding="utf-8")


def marca(root: str) -> float:
    """Stamp of the existing check mark (0 when there is no mark yet)."""
    try:
        return os.path.getmtime(os.path.join(root, MARCA_CHECK))
    except OSError:
        return 0.0


def _nuevas(ruta: str, offset: int) -> tuple[list[str], int]:
    """Lee solo los bytes nuevos; devuelve (líneas completas, offset siguiente)."""
    try:
        with open(ruta, "rb") as archivo:
            archivo.seek(offset)
            datos = archivo.read()
    except OSError:
        return [], offset
    partes = datos.split(b"\n")
    return ([p.decode("utf-8", "replace") for p in partes[:-1]],
            offset + len(datos) - len(partes[-1]))


def _rojo(fila: dict) -> bool:
    texto = " ".join(str(fila.get(k) or "") for k in
                     ("estado", "resultado", "veredicto", "motivo")).lower()
    return any(palabra in texto for palabra in ROJOS)


def _gate(linea: str, desde: float) -> str | None:
    try:
        fila = json.loads(linea)
    except ValueError:
        return None
    if not isinstance(fila, dict) or not _rojo(fila):
        return None
    sello = _records.epoch(fila.get("encolado_ts") or fila.get("ts")) or 0
    if sello < desde:
        return None
    return f"gate-cola {fila.get('id', '?')}: {json.dumps(fila, ensure_ascii=False, sort_keys=True)}"


def _buzon(linea: str, desde: float) -> str | None:
    if "[bloqueo]" not in linea.lower():
        return None
    sello = _records.sello_linea(linea) or 0
    if sello < desde:
        return None
    return " ".join(linea.split())


def _incoherente(pid: str, datos: dict, ruta: str, desde: float) -> str | None:
    sello = _records.epoch(datos.get("fecha") or datos.get("created")) or 0
    if not sello and os.path.isfile(ruta):
        sello = os.path.getmtime(ruta)
    if sello < desde:
        return None
    estado = datos.get("status")
    if estado == "delivered" and not datos.get("pr") and not datos.get("rojo"):
        return f"recibo {pid}: delivered y verde sin pr"
    if estado == "lanzado" and not datos.get("session") and not datos.get("commit"):
        return f"recibo {pid}: lanzado sin dev ni commit"
    return None


def delta(root: str, gestion: str | None = None, *, desde: float | None = None,
          ahora=None, offsets: dict | None = None) -> tuple[list[str], dict, str]:
    """(evidencias, offsets nuevos, aviso de recorte) desde la marca del check."""
    gestion = gestion or os.path.dirname(os.path.abspath(root))
    desde = marca(root) if desde is None else float(desde)
    usados = dict(offsets or {})
    ev: list[str] = []
    cola = os.path.join(gestion, ".sesiones", _records.COLA_GATES)
    lineas, usados[cola] = _nuevas(cola, usados.get(cola, 0))
    for linea in lineas:
        texto = _gate(linea, desde)
        if texto:
            ev.append(texto)
    for buzon in sorted(glob.glob(os.path.join(root, "*.md"))):
        lineas, usados[buzon] = _nuevas(buzon, usados.get(buzon, 0))
        for linea in lineas:
            texto = _buzon(linea, desde)
            if texto:
                ev.append(texto)
    for pid, datos, ruta in _records.recibos(root):
        if usados.get(str(ruta)):
            continue
        texto = _incoherente(str(pid), datos, str(ruta), desde)
        if texto:
            ev.append(texto)
            usados[str(ruta)] = 1
            continue
        pr = datos.get("pr")
        if pr and not datos.get("merge") and datos.get("status") not in _records.FINAL:
            sello = _records.epoch(datos.get("fecha") or datos.get("created")) or 0
            if not sello and os.path.isfile(ruta):
                sello = os.path.getmtime(ruta)
            if sello and sello <= desde:
                ev.append(f"recibo {pid}: PR #{pr} abierta sin movimiento desde {int(sello)}")
                usados[str(ruta)] = 1
    tope = int(umbrales.leer(root).get("delta_max_filas", umbrales.POR_DEFECTO["delta_max_filas"]))
    recorte = ""
    if len(ev) > tope:
        recorte = f"Delta recortado a las {tope} filas más recientes de {len(ev)}."
        ev = ev[-tope:]
    return ev, usados, recorte


def leer_veredicto(ruta: str) -> dict:
    """Lista de hallazgos fail-closed: ausente o mal formado => sin avisos."""
    try:
        datos = json.loads(Path(ruta).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {"valido": False, "hallazgos": [], "detalle": "veredicto ausente o inválido"}
    if not isinstance(datos, list):
        return {"valido": False, "hallazgos": [], "detalle": "el veredicto debe ser una lista"}
    for hallazgo in datos:
        if not isinstance(hallazgo, dict) or any(campo not in hallazgo for campo in CAMPOS):
            return {"valido": False, "hallazgos": [], "detalle": "hallazgo incompleto"}
    return {"valido": True, "hallazgos": datos, "detalle": ""}


def hash_evidencia(hallazgo: dict) -> str:
    """Head estable del hecho: el hash de la evidencia literal, no del texto del aviso."""
    return hashlib.sha256(str(hallazgo.get("evidencia_literal", "")).encode("utf-8")).hexdigest()


def _ya_con_aviso(root: str, gestion: str, hallazgo: dict, ahora=None) -> bool:
    # RUST-32: state-store dedup retired; route dedup plus ticket files remain.
    objeto = str(hallazgo.get("clave") or hallazgo.get("sintoma") or "")
    _ = (root, ahora, objeto)
    texto = json.dumps(hallazgo, ensure_ascii=False)
    return any(Path(t).stem in texto
               for t in glob.glob(os.path.join(gestion, "epic-*", "tickets", "*.md")))


def pasar(root: str, gestion: str | None = None, *, ahora=None,
          lanzar_fn=None, veredicto_fn=None, enviar_fn=None, sha: str = "") -> dict:
    """Una pasada: delta, cupo, sesión y un [bloqueo] por hallazgo nuevo."""
    gestion = gestion or os.path.dirname(os.path.abspath(root))
    estado = estado_dia(gestion, ahora)
    tope = int(umbrales.leer(root).get("caza_max_dia", umbrales.POR_DEFECTO["caza_max_dia"]))
    if len(estado["sesiones"]) >= tope:
        return {"sesion": None, "mensajes": 0, "motivo": "cupo"}
    ev, offsets, recorte = delta(root, gestion, ahora=ahora,
                                 offsets=estado["offsets"])
    if not ev:
        return {"sesion": None, "mensajes": 0, "motivo": "delta-vacio"}
    id_pedido = f"caza-{dia_de(ahora)}-{len(estado['sesiones']) + 1}"
    expected = os.path.join(root, SALIDA, id_pedido + ".json")
    lanzar = lanzar_fn or _lanzar
    proyecto = _repo_de(root) or ""
    sid = lanzar(root, id_pedido, "\n".join(ev), expected=expected, sha=sha,
                 base=sha, proyecto=proyecto, recorte=recorte,
                 destino=roles.po(root))
    if not sid:
        return {"sesion": None, "mensajes": 0, "motivo": "sin-sesion"}
    estado["sesiones"].append(sid)
    estado["offsets"].update(offsets)
    guardar_dia(gestion, estado, ahora)
    veredicto = (veredicto_fn or leer_veredicto)(expected)
    if not veredicto.get("valido"):
        print(f"caza: {id_pedido}: {veredicto.get('detalle')}", file=sys.stderr)
        return {"sesion": sid, "mensajes": 0, "motivo": "veredicto-invalido"}
    enviar = enviar_fn or ruteo.enviar
    enviados = 0
    for hallazgo in veredicto["hallazgos"]:
        if _ya_con_aviso(root, gestion, hallazgo, ahora):
            continue
        clave = str(hallazgo["clave"])
        texto = (f"[bloqueo] caza {clave}: {hallazgo['sintoma']} "
                 f"({hallazgo['causa_probable']})")
        if enviar(root, "bloqueo", CAZA, texto, hecho=f"caza:{clave}",
                  objeto=clave, head=hash_evidencia(hallazgo)):
            enviados += 1
    return {"sesion": sid, "mensajes": enviados, "motivo": "ok"}


def _lanzar(root, id_pedido, evidencias, **opciones):
    """Entrada al worktree, declarada allí; el barrido no conoce el adapter."""
    import worktree.reviewer as reviewer  # diferido: sweep (3) -> worktree (2), sin arista nueva
    if not opciones.get("sha") and opciones.get("proyecto"):
        head = subprocess.run(["git", "-C", opciones["proyecto"], "rev-parse", "HEAD"],
                              capture_output=True, text=True)
        if head.returncode == 0 and head.stdout.strip():
            opciones["sha"] = opciones["base"] = head.stdout.strip()
    return reviewer.lanzar_patrulla(root, id_pedido, evidencias, **opciones)
