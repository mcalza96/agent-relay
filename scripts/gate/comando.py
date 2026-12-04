"""Bounded-red argv construction, outside the core.

`gate/red.py` belongs to the core and the NUCLEO-SIN-LENGUAJE lock forbids
language literals there; this module is their home outside the core, without
copying or changing the decision: the contract still decides `rojo` and the
patterns, the gate still decides discovery. Ports the deleted
`scripts/gate/comando_rojo.py` one to one; the Rust twin lives in
`relay-gate::red_command` (RUST-40, M-218 clause a).
"""
from __future__ import annotations

import os
import shlex
from pathlib import Path


def construir(proyecto, rutas, contrato, gestion, puerta):
    """(command, extra_env, tests) of the bounded red; single decision point.

    Same logic as always: `puerta` arrives as a parameter so this module does
    not import the gate and no new edge shows up in `capas.txt`.
    """
    rutas = sorted(p for p in rutas if contrato.es_test(proyecto, p))
    plantilla = contrato.rojo(proyecto)
    if plantilla is not None:
        prueba = " ".join(shlex.quote(p) for p in rutas)
        return plantilla.replace("{tests}", prueba), None, list(rutas)
    comando_gate = gestion.gate(proyecto)
    forma = puerta._forma_descubrimiento(comando_gate)
    modulos = sorted(p[:-3].replace("/", ".") for p in rutas if p.endswith(".py"))
    pys = [r for r in rutas if r.endswith(".py")]
    if forma is not None:
        dirdesc = forma[2]
        pref = "" if dirdesc in (".", "./") else dirdesc.rstrip("/") + "/"
        if pys and all(r.startswith(pref) and "/" not in r[len(pref):] for r in pys):
            stems = sorted(Path(r).stem for r in pys)
            reescrito = puerta._comando_incremental(comando_gate, stems)
            if reescrito is not None:
                argv, dd = reescrito
                anterior = os.environ.get("PYTHONPATH", "")
                partes = [p for p in anterior.split(os.pathsep) if p and p != dd]
                extra = {"PYTHONPATH": os.pathsep.join([dd] + partes)}
                return shlex.join(argv), extra, stems
    return "python3 -m unittest " + " ".join(modulos), None, modulos
