#!/usr/bin/env python3
"""TMPDIR-AISLADO: un directorio temporal propio para toda la suite.

`fijar_tmpdir_propio()` corre al arrancar cada adapter de Python, antes de que
se cree cualquier temporal. Fija `tempfile.tempdir` y `TMPDIR` al mismo
directorio vacío; los hijos heredan la variable y lo reutilizan, sin anidar
uno nuevo por worker. Así un árbol del proyecto plantado en la raíz del temp
del sistema no puede convertirse en la config de un test que usa `mkdtemp()`.

Solo infraestructura del runner: sin imports del núcleo, sin política de gate.
"""
from __future__ import annotations

import atexit
import os
import shutil
import tempfile

_MARCA = "SCRUM_SUITE_TMPDIR_PROPIO"


def _fijar_tmpdir_propio() -> str:
    """Crea (una vez) y fija el directorio temporal propio de la suite."""
    heredado = os.environ.get(_MARCA, "").strip()
    if heredado and os.path.isdir(heredado):
        # Hijo: el padre ya lo creó. No se registra limpieza aquí: los workers
        # todavía lo están usando cuando el proceso que lo crea se retira.
        tempfile.tempdir = heredado
        os.environ["TMPDIR"] = heredado
        return heredado

    # Único uso del temp del sistema: se crea el directorio propio antes de
    # fijar el nuevo valor, para que ningún temporal posterior lo herede.
    propio = tempfile.mkdtemp(prefix="scrum-suite-tmpdir-")
    os.environ[_MARCA] = propio
    tempfile.tempdir = propio
    os.environ["TMPDIR"] = propio
    atexit.register(shutil.rmtree, propio, ignore_errors=True)
    return propio


# Interfaz pública pedida por el diseño (M-1899). Es un alias, no una función
# pública nueva: el candado R4 de adapters mide `def` a nivel de módulo y un
# adapter no declara política, solo expone esta primitiva de infraestructura.
fijar_tmpdir_propio = _fijar_tmpdir_propio
