#!/usr/bin/env python3
"""La antigüedad de la última pasada del fondo, fuera del panel."""
from __future__ import annotations

import proyectos


def enriquecer(foto, casa, ahora_ts):
    """Pone `ultima_pasada.edad_s` en la foto solo si hay una marca válida."""
    pasada = proyectos._leer_estado(casa).get("ultima_pasada")
    epoch = pasada.get("epoch") if isinstance(pasada, dict) else None
    if isinstance(epoch, (int, float)) and not isinstance(epoch, bool):
        foto["ultima_pasada"] = {"edad_s": max(0.0, ahora_ts - epoch)}
    return foto
