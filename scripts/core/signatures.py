#!/usr/bin/env python3
"""Firmas de fricción (DREAM F2). PUENTE RUST-84B: detectores al binario.

La detección vive en `relay signatures <op> --payload-json`
(`relay-observe::firmas`); acá se conserva la API y cada detector delega
en `core/rust_puente.py`. `_linea_bloqueo`, `REGLAS_GUARD` y los ayudantes
viven en `core.records` y se re-exportan para `session_archive`,
`observe/*`, `test_guard` y `test_sync_reglas`.
"""
from core import rust_puente as _puente
from core.records import (_consciente, _linea_bloqueo, _parse_iso, _p90,
                          _repo_dream, REGLAS_GUARD, filas_jsonl as _filas_jsonl)


def repeticion(eventos, umbral=3):
    return _puente.llamar("signatures repetition", {"eventos": eventos, "umbral": umbral})["firmas"]


def error_herramienta(eventos):
    return _puente.llamar("signatures tool_error", {"eventos": eventos})["firmas"]


def error_turno(errores):
    return _puente.llamar("signatures turn_error", {"errores": errores})["firmas"]


def bloqueo_guard(bloqueos_log, sid=None):
    return _puente.llamar("signatures guard_block", {"bloqueos": bloqueos_log, "sid": sid})["firmas"]


def bloqueo_primera_vez(bloqueos_log, sid=None):
    return _puente.llamar("signatures guard_first_seen", {"bloqueos": bloqueos_log, "sid": sid})["n"]


def compactacion(eventos):
    return _puente.llamar("signatures compaction", {"eventos": eventos})["firmas"]
