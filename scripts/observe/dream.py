#!/usr/bin/env python3
"""Disparo manual del dream con cursor (épica DREAM, F3). Sin cron: el dueño
decide cuándo soñar.

Uso: `python3 scripts/dream.py <cmd> ...`; la referencia es el USO
generado desde la tabla DESPACHO (`dream.py` sin args lo imprime).
Este docstring no duplica la lista por comando (se desactualiza).

Cursor posicional: `.sesiones/dream/cursor.json = {"filas": N}` (cantidad de
filas de `metricas.jsonl` ya procesadas; el archivo es append-only). Las filas
nuevas son `filas[N:]`, sin comparar inicios: una sesión con inicio anterior
archivada después del cursor igual se procesa.

Paquete único por corrida: `.sesiones/dream/<fecha>/<desde_fila>-<hasta_fila>.json`
(`<fecha>` = fecha de `hasta`, el mayor inicio ISO del lote; si el lote no trae
inicios válidos, la fecha de corrida). Reintentar tras una caída regenera el
mismo nombre con contenido idéntico (el cursor solo avanza al escribir el
paquete nuevo).

Supuestos (PLAN F3, forma de la fila en `scripts/archivo_sesiones.py`):
- `<gestion>/.sesiones/metricas.jsonl`: una fila por sesión archivada, con
  `inicio` (ISO), `firmas` ([{clase, clave, n, ...}]), `ticket`, `archivo` y
  `gen_ai.conversation.id`.
- Cada sesión archivada cuenta como un dev distinto (un intento de agente):
  `devs` = sesiones distintas que tocan la firma. `n` = suma de ocurrencias.
  Una firma con `devs >= 2` es «punto crítico» visible, no impuesto.
- `preparar` sin filas nuevas no escribe nada y no mueve el cursor
  (re-ejecutable sin duplicar).
- El paquete trae firmas agregadas más los resúmenes de `gates.jsonl`
  (rojos reales, top de fallos, rojos sin fallos, árboles con rojo y verde),
  `ciclo` y `pmpo`: lee, no copia filas.

No toca F4–F8, `metricas()` ni su esquema, cron ni `wake.py`.
"""
from __future__ import annotations

# API pública: nombres que otros módulos y tests leen de `dream`. El código
# vive en `dream_parts/`; acá solo se reexporta (ESTRUCTURA-CORTE-DREAM).
import subprocess  # noqa: F401 -- compat: `mock.patch.object(dream.subprocess, "run", ...)`
import datetime  # noqa: F401
import glob  # noqa: F401
import json  # noqa: F401
import os  # noqa: F401
import re  # noqa: F401
import statistics  # noqa: F401
import sys

import core.session_archive as archivo_sesiones  # noqa: F401
import core.signatures as firmas  # noqa: F401
import messaging.mailbox as inbox_mod  # noqa: F401
import observe.observe as observa_mod  # noqa: F401
import observe.pulse as pulso  # noqa: F401
import core.records as registros  # noqa: F401
import core.roles as roles  # noqa: F401
import core.thresholds as umbrales_mod  # noqa: F401
from core import paths as _paths  # noqa: F401
from worktree.state import recibos as leer_recibos  # noqa: F401
from core.signatures import _consciente, _filas_jsonl, _p90, _parse_iso, _repo_dream  # noqa: F401
from observe.pulse import _corridas_gate, _rojo_sin_fix_estado  # noqa: F401


# LANZAMIENTOS-UN-LECTOR: el candado lee esta ruta, así que el único lector
# del log de lanzamientos sigue definido acá; `dream_parts.cycle` lo trae
# en forma perezosa. Código sin cambios respecto del archivo partido.
def _ciclo_lanzamientos(gestion: str) -> dict:
    """(ts, id) por ticket desde el lector canónico del log; rotas se saltan."""
    out: dict = {}
    for e in inbox_mod.launch_records(os.path.join(gestion, "inbox")):
        if not e.get("ticket"):
            continue
        ts = _parse_iso(e.get("ts"))
        rid = e.get("id") if isinstance(e.get("id"), str) else None
        if ts is None and rid is None:
            continue
        out.setdefault(str(e["ticket"]), []).append(
            (_consciente(ts) if ts is not None else None, rid))
    return out


from .dream_parts.state import (
    CURSOR, DIR, DREAM, ESQUEMA_PAQUETE, GATES, METRICAS, PROPUESTOS,
    _agregar, _escribir_json, _leer_cursor, _leer_filas, _linea_firma,
    _nuevas, _resumen_seguro, _rutas, estado, preparar,
)
from .dream_parts.effect import (
    _EfectoSinComparar, _fecha_merge, efecto,
)
from .dream_parts.recalc import (
    _CLASES_FUERA, _eventos_gz, _firmas_desde_archivo, recalcular,
)
from .dream_parts.thresholds import (
    GATE_ACTUAL, TICKET_ACTUAL, UMBRAL_MIN_N, VENTANA_DIAS,
    _cambio_umbrales, _duracion, _en_ventana, _linea, _propuesta, _repo_de,
    _sanos_gate, _sanos_ticket, _ventana, _vigente, umbrales,
)
from .dream_parts.cycle import (
    _ciclo_hora_merge, _ciclo_num, _ciclo_recibos,
    _ciclo_sesiones, _ciclo_stat, ciclo,
)
from .dream_parts.pmpo import (
    CERRADO_ESTADO_PMPO, DEVOLUCION_PMPO, ETIQUETA_INICIAL_PMPO,
    ID_TICKET_PMPO, INTEGRADO_PMPO, NUM_MENSAJE_PMPO,
    _cerrados_status_pmpo, _es_devolucion_pmpo, _num_mensaje_pmpo,
    _num_pmpo, _sello_pmpo, _tickets_pmpo, bloqueos_pmpo, buzones_pmpo,
    cerrados_pmpo, costo_pmpo, gates_pmpo, pmpo, respuesta_pmpo,
    rework_pmpo, tickets_pmpo, wakes_pmpo,
)
from .dream_parts.dispatch import (
    DESPACHO, USO, _USO_ARGS, _cli_efecto, _cli_observa, _cli_umbrales,
    _cli_una_gestion, _uso, main as _main,
)


# RELAY-DESPACHO-DIRECTO: relay decide si despacha leyendo el AST de esta
# fachada, así que `main` se declara acá (no solo se reexporta). La
# implementación sigue en `dream_parts.dispatch`; el lector no carga de más.
def main(argv: list[str]) -> int:
    return _main(argv)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
