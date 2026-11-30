#!/usr/bin/env python3
"""PULSO-ROLES: estado de las sesiones PO/PM, muestreado una sola vez.

PULSO lo llama al armar la foto; el panel solo pinta lo que aquí se expone.
El puerto del harness se resuelve tarde y nunca se nombra en `pulso.py` ni en
`panel.py`: el nombre sale del registro, no de un literal del núcleo.
"""
from __future__ import annotations

import datetime
import os

import destino_valido
import estilo
import pm_sessions
import registros
import roles

# Vacío fail-closed: sin muestreo o con el registro/puerto caído, nadie inventa
# estados. La columna dice CIEGO:sesiones y la expansión no muestra sublíneas.
VACIO = {"po": {"buzon": "", "estado": "sin sesión", "linea": "", "min": None},
         "pms": [], "activos": 0, "registrados": 0, "po_vivo": False,
         "lanzables": False, "ciego": True, "alerta": False}

_ESTADOS = {"ocupada": "trabajando", "inactiva": "ocioso", "muerta": "muerto"}


def _puerto_de(root, nombre, puerto=None):
    """Inyección para tests; en producción, el puerto declarado por el registro."""
    if puerto is not None:
        return puerto(root, nombre) if callable(puerto) else puerto
    from dw.nucleo import lanzar_modulo
    lanzar = lanzar_modulo()
    import harness
    return harness.cargar(harness._dir_adapters(), nombre or lanzar.propio()).crear(root)


def _min(root, buzon, ahora_ts, mensajes=None):
    """Minutos desde el último mensaje del buzón; None si no hay sellos.

    Con `mensajes` (los que `pulso` ya leyó en su pasada) no abre ni parsea nada:
    el buzón no cacheado simplemente no tiene minuto, no se inventa.
    """
    if mensajes is None:
        import inbox
        try:
            msgs = inbox.messages(root, buzon)
        except (OSError, ValueError):
            return None
    else:
        if buzon not in mensajes:
            return None
        msgs = mensajes[buzon]
    sellos = [s for s in (registros.epoch(m.sent) for m in msgs) if s is not None]
    return round(max(0.0, (ahora_ts - max(sellos)) / 60), 1) if sellos else None


def _lineas(root, lector=None):
    """Buzón PM -> `pm/<línea>` abierta; vacío si el registro de líneas falla."""
    import inbox
    try:
        if lector is not None:
            abiertas = lector.lineas(root)
        else:
            from dw import estado as motor  # perezoso: el memo vive en el motor
            memo = motor._AMBITO.get()
            abiertas = (memo.lineas(root) if memo is not None
                        and motor._igual_ruta(getattr(memo, "root", ""), root)
                        else inbox._lineas_abiertas(root))
        return {ln["pm"]: "pm/" + str(ln["linea"])
                for ln in abiertas if ln.get("pm") and ln.get("linea")}
    except (OSError, ValueError, TypeError):
        return {}


def sesiones(root, ahora_ts=None, puerto=None, listos=None, mensajes=None, lector=None) -> dict:
    """Lee el registro y el puerto UNA vez; devuelve el estado PO/PM del proyecto.

    `listos` y `mensajes` son lo que `pulso` ya calculó en la misma pasada:
    reutilizarlos evita una segunda evaluación de `lanzables` y reparsear buzones.
    """
    ahora = ahora_ts if isinstance(ahora_ts, (int, float)) else (
        datetime.datetime.now().astimezone().timestamp())
    raiz = os.path.join(root, "inbox")   # buzones, registro y puerto viven aquí
    try:
        registro = pm_sessions.registry(raiz)
    except Exception:
        return dict(VACIO)
    if not isinstance(registro, dict):
        return dict(VACIO)
    try:
        po = roles.po(raiz)
    except Exception:
        return dict(VACIO)
    abiertas = _lineas(raiz, lector)
    puertos, ciego = {}, [False]

    def estado_de(sid, nombre):
        if not sid:
            return "sin sesión"
        try:
            if nombre not in puertos:
                puertos[nombre] = _puerto_de(raiz, nombre, puerto)
            crudo = puertos[nombre].estado(sid).get("estado")
        except Exception:
            ciego[0] = True
            return "sin sesión"
        if crudo not in _ESTADOS:
            ciego[0] = True
            return "sin sesión"
        return _ESTADOS[crudo]

    def entrada(buzon):
        dato = registro.get(buzon)
        return dato if isinstance(dato, dict) else {}

    po_estado = estado_de(destino_valido.sesion_de(registro.get(po)),
                          entrada(po).get("harness"))
    po_vivo = po_estado in ("trabajando", "ocioso")
    fila_po = {"buzon": po, "estado": po_estado, "linea": "",
               "min": _min(raiz, po, ahora, mensajes)}
    pms = []
    for buzon, dato in sorted(registro.items()):
        if buzon == po or not str(buzon).startswith("PM-"):
            continue
        sid = destino_valido.sesion_de(dato)
        if sid is None:                      # mismo criterio que destino_valido
            continue
        nombre = dato.get("harness") if isinstance(dato, dict) else None
        pms.append({"buzon": buzon, "estado": estado_de(sid, nombre),
                    "linea": abiertas.get(buzon, ""),
                    "min": _min(raiz, buzon, ahora, mensajes)})
    if ciego[0]:
        return dict(VACIO)
    activos = sum(1 for p in pms if p["estado"] == "trabajando")
    if listos is None:
        try:
            import lanzables
            listos = any(f.get("motivo") is None for f in lanzables.lanzables(root))
        except Exception:
            listos = False
    listos = bool(listos)
    return {"po": fila_po, "pms": pms, "activos": activos, "registrados": len(pms),
            "po_vivo": po_vivo, "lanzables": listos, "ciego": False,
            "alerta": (not po_vivo) or (listos and activos == 0)}


def celda(sesiones_: dict | None, modo=None) -> str:
    """Celda `PO✓ a/b` o `PO✗ a/b`, con la marca existente si hay alerta."""
    if not sesiones_ or sesiones_.get("ciego"):
        return "CIEGO:sesiones"
    texto = ("PO✓ " if sesiones_.get("po_vivo") else "PO✗ ")
    texto += f"{sesiones_.get('activos', 0)}/{sesiones_.get('registrados', 0)}"
    if sesiones_.get("alerta"):
        marca = estilo.marca("regular", modo=modo)
        if marca:
            texto = marca + texto
    return estilo.pintar(texto, color=estilo.COLOR_NIVEL.get("regular")
                         if sesiones_.get("alerta") else None, modo=modo)


def filas(sesiones_: dict | None) -> list[str]:
    """Sublíneas de la expansión: rótulo corto, PO primero y luego los PMs."""
    if not sesiones_ or sesiones_.get("ciego"):
        return []
    out = ["    PO/PMs"]
    for fila in [sesiones_.get("po") or {}] + list(sesiones_.get("pms") or []):
        minuto = fila.get("min")
        out.append("    " + f"{str(fila.get('buzon') or ''):<16} "
                   f"{str(fila.get('estado') or ''):<11} "
                   f"{str(fila.get('linea') or ''):<18} "
                   f"{'' if minuto is None else str(minuto) + ' min'}")
    return out
