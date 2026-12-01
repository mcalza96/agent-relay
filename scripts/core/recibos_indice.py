"""Módulo propio declarado por RECIBOS-SIN-BARRIDO-CUADRATICO.

Casa de lo que no cabe en `gate/queue.py` sin comprimir sentencias bajo el
trinquete 677: la medición del hilo vigía (duración por muestra). El aviso de
«vigía lento» se fue a la métrica (AVISOS-SOLO-CON-ACCION): la fila del jsonl
trae `lenta`, sin correo nuevo. `gate_cola` solo delega aquí; el barrido y el
enrutamiento se importan dentro de la función para no crear aristas nuevas.
"""
import json
import sys
import time
from datetime import datetime


def vigia(gestion: str, intervalo: float, parar, muestra=None) -> None:
    """Espera desde el FINAL de cada muestra, sin solape; mide y anota cada una."""
    from core import sweep_primitives as _fondo
    import core.thresholds as umbrales
    # R3 (M-2281): `muestra` llega como parámetro de quien orquesta (gate_cola),
    # no se resuelve en un registro global. Sin muestra, no hay pasada.
    while not parar.wait(intervalo):
        try:
            t0 = time.monotonic()
            if muestra is None:  # nadie inscribió el muestreo: no hay pasada
                break
            muestra(gestion)
            d = round(time.monotonic() - t0, 3)
            umbral = umbrales.leer(gestion).get("vigia_lento_s", 2)
            with open(_fondo.ruta_vigia(gestion), "a", encoding="utf-8") as f:
                f.write(json.dumps({"ts": datetime.now().astimezone().isoformat(timespec="seconds"),
                                    "duracion_s": d, "lenta": d > umbral}) + "\n")
        except Exception as exc:
            print(f"[vigía] muestreo falló: {exc}", file=sys.stderr)
