"""Construcción del argv del rojo cuando el proyecto no declara `rojo`.

CORTE-CAPAS-CORE R3: los literales que nombran el lenguaje viven aquí.
`gate/red.py` pertenece al núcleo y el candado NUCLEO-SIN-LENGUAJE exige allí
cero menciones; este módulo es su casa fuera del núcleo, sin copiar ni cambiar
la decisión: la plantilla la da el contrato y la descubierta la da el gate.
"""
from __future__ import annotations

import os
import shlex
from pathlib import Path

EXTENSION = ".py"
CLAVE_ENTORNO = "PYTHONPATH"
INTERPRETE = "python3"
MODULO = "unittest"


def construir(proyecto, rutas, contrato, gestion, puerta):
    """(comando, extra_env, tests) del rojo acotado; un solo punto de decisión.

    Misma lógica de siempre: `puerta` llega como parámetro para que este módulo
    no importe al gate y no aparezca una arista nueva en `capas.txt`.
    """
    rutas = sorted(p for p in rutas if contrato.es_test(proyecto, p))
    plantilla = contrato.rojo(proyecto)
    if plantilla is not None:
        prueba = " ".join(shlex.quote(p) for p in rutas)
        return plantilla.replace("{tests}", prueba), None, list(rutas)
    comando_gate = gestion.gate(proyecto)
    forma = puerta._forma_descubrimiento(comando_gate)
    modulos = sorted(p[:-len(EXTENSION)].replace("/", ".")
                     for p in rutas if p.endswith(EXTENSION))
    pys = [r for r in rutas if r.endswith(EXTENSION)]
    if forma is not None:
        dirdesc = forma[2]
        pref = "" if dirdesc in (".", "./") else dirdesc.rstrip("/") + "/"
        if pys and all(r.startswith(pref) and "/" not in r[len(pref):] for r in pys):
            stems = sorted(Path(r).stem for r in pys)
            reescrito = puerta._comando_incremental(comando_gate, stems)
            if reescrito is not None:
                argv, dd = reescrito
                anterior = os.environ.get(CLAVE_ENTORNO, "")
                partes = [p for p in anterior.split(os.pathsep) if p and p != dd]
                extra = {CLAVE_ENTORNO: os.pathsep.join([dd] + partes)}
                return shlex.join(argv), extra, stems
    return INTERPRETE + " -m " + MODULO + " " + " ".join(modulos), None, modulos
