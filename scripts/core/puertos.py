"""CORTE-CAPAS-MAILBOX: puertos de capa 0 para servicios de capas superiores.

El buzón pide un SERVICIO por nombre; no importa al proveedor. El proveedor se
inscribe con `registrar(modulo, atributo)` al cargarse y `llamar` resuelve el
atributo en tiempo de llamada (así los dobles que parchean el módulo siguen
funcionando exactamente como antes). La tabla `_RUTAS` solo declare dónde se
inscribe cada proveedor, para que la entrada CLI que no ha cargado todavía ese
módulo pueda cargarlo una vez: es composición diferida, no un import del buzón.

Ninguna función se copia: la implementación sigue siendo la del proveedor.
"""
from __future__ import annotations

import importlib
import sys

# puerto -> (módulo del proveedor, atributo). Dato de composición, no import.
_RUTAS = {
    "descongelar": ("dw.congela", "exigir_descongelado"),
    "quieto_linea": ("dw.lineas", "quieto_en_linea"),
    "lock_lanzar": ("dw.transicion", "launch_lock_unico"),
    "transicionar": ("dw.transicion", "transicionar"),
    "seccion_check": ("gate_cola", "seccion_check"),
    "aviso_despertar": ("despertar", "aviso_wake"),
    "texto_pending": ("despertar", "texto_pending"),
    "retomar_pendientes": ("despertar", "retomar_pendientes"),
    "registrar_sesion": ("despertar", "registrar_sesion"),
    "ui_de_pr": ("dw.aprobaciones", "_ui_de_pr"),
    "politica_firmas": ("dw.aprobaciones", "politica"),
}

_ADAPTADORES: dict[str, tuple[str, str]] = {}


def registrar(puerto: str, modulo: str, atributo: str) -> None:
    """El proveedor se inscribe: desde aquí en adelante responde por `puerto`."""
    _ADAPTADORES[puerto] = (modulo, atributo)


def llamar(puerto: str, *args, **kwargs):
    """Resuelve el proveedor inscrito y lo llama con los mismos argumentos."""
    modulo, atributo = _ADAPTADORES.get(puerto) or _RUTAS[puerto]
    objetivo = sys.modules.get(modulo)
    if objetivo is None:
        objetivo = importlib.import_module(modulo)
    return getattr(objetivo, atributo)(*args, **kwargs)
