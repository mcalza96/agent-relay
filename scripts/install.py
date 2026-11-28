#!/usr/bin/env python3
"""Instala entradas mínimas; nunca copia la implementación. --check detecta réplicas."""
# Entrada fija de la raíz (DUDA 4b): el código vive en dist.install.
import runpy

from core import paths as _paths
from core.bridge import alias
from dist.install import *  # noqa: F401,F403 -- reexporta la implementación

alias("install")

if __name__ == "__main__":
    runpy.run_path(str(_paths.script("install")), run_name="__main__")
