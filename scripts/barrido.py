#!/usr/bin/env python3
"""Avisos del barrido sobre el reap (REAP-COSTO).

Una pasada del reap que supera `umbrales.reap_alarma_s` deja de ser ruido
silencioso: avisa al PO para que el dueno vea la carga y decida si el intervalo
puede volver a 60 s. El aviso es el unico punto de escritura; lo llaman los
adapters al terminar una pasada, con el doble de `send` en los tests.

Sin `main()`: es una libreria, no un modulo despachable por relay.py.
"""
from __future__ import annotations

import inbox

# Guard del reap incremental. Vive aqui y no en wake.py porque el puerto
# opencode carga su propia instancia de wake.py: las dos comparten este modulo
# (importado por nombre), así que la restricción de lectura llega al
# `find_all_sessions` que usa `h.sesiones()` en producción.
CANDIDATAS_REAP: dict = {}


def avisar_reap_lento(root, duracion_s, umbral_s, buzon=None, send=None):
    """Avisa al PO si la pasada tardo mas del umbral; sino no escribe nada.

    `send(root, "PO", "barrido", texto)` es el unico efecto. Retorna el texto
    del aviso, o None cuando la pasada esta dentro del umbral.
    """
    if duracion_s <= umbral_s:
        return None
    destino = buzon or root
    texto = (f"[bloqueo] reap de {destino} tardo {duracion_s:.0f} s "
             f"(umbral {umbral_s:g} s): la maquina quedo al 100% de CPU. "
             f"Revisa <gestion>/.sesiones/reap.jsonl antes de bajar el intervalo a 60 s.")
    (send or inbox.send)(root, "PO", "barrido", texto)
    return texto
