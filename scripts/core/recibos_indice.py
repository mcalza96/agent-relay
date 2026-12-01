"""Módulo propio declarado por RECIBOS-SIN-BARRIDO-CUADRATICO.

Casa de lo que no cabe en `gate/queue.py` sin comprimir sentencias bajo el
trinquete 677: la medición del hilo vigía (duración por muestra y un aviso
cuando pasa de 2 s). `gate_cola` solo delega aquí; el barrido y el enrutamiento
se importan dentro de la función para no crear aristas nuevas en `capas.txt`.
"""
import json
import os
import sys
import time
from datetime import datetime


def vigia(gestion: str, intervalo: float, parar, muestra=None) -> None:
    """Espera desde el FINAL de cada muestra, sin solape; avisa una sola vez."""
    from core import sweep_primitives as _fondo
    import core.roles as roles
    import messaging.routing as ruteo
    # R3 (M-2281): `muestra` llega como parámetro de quien orquesta (gate_cola),
    # no se resuelve en un registro global. Sin muestra, no hay pasada.
    avisado = False
    while not parar.wait(intervalo):
        try:
            t0 = time.monotonic()
            if muestra is None:  # nadie inscribió el muestreo: no hay pasada
                break
            muestra(gestion)
            d = round(time.monotonic() - t0, 3)
            with open(_fondo.ruta_vigia(gestion), "a", encoding="utf-8") as f:
                f.write(json.dumps({"ts": datetime.now().astimezone().isoformat(timespec="seconds"), "duracion_s": d}) + "\n")
            if d > 2 and not avisado:
                avisado = True
                ruteo.enviar(os.path.join(gestion, "inbox"), "resultado", "check", f"[aviso] vigía lento: {d} s en {gestion}", pm=roles.po())
        except Exception as exc:
            print(f"[vigía] muestreo falló: {exc}", file=sys.stderr)
