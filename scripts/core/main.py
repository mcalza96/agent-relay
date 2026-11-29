"""Primitiva de main: una sola decisión de qué ref es main y cómo leer su SHA.

Toda lectura de main pasa por `REF` / `sha()`. El main LOCAL (`LOCAL`) solo
existe para escribirlo: la fila lo empuja y la sincronización del checkout lo
avanza, siempre desde lo que diga `REF`. Sin alias de compatibilidad: si un
módulo necesita main, importa de aquí.
"""
from __future__ import annotations

import subprocess

REF = "refs/remotes/origin/main"      # única ref que se LEE
REMOTO = "origin/main"                 # grafía corta de la misma ref
LOCAL = "refs/heads/main"              # único nombre que se ESCRIBE (fila y sincronía)
NOMBRE = "main"                        # nombre de la rama (fetch, --base, claves)
ARBOL = REMOTO + "^{tree}"
COMMIT = REF + "^{commit}"


def sha(project: str, git=None) -> str:
    """SHA de `REF` tal como está en el ref remoto local; '' si no existe.

    Nunca mira `LOCAL`: el main del checkout compartido nadie lo sincroniza.
    El `git` es inyectable para los dobles (`git(project, *args) -> str`).
    """
    try:
        if git is not None:
            salida = git(project, "rev-parse", "--verify", COMMIT)
            return salida.strip() if salida else ""
        done = subprocess.run(["git", "-C", project, "rev-parse", "--verify", COMMIT],
                              capture_output=True, text=True)
        return done.stdout.strip() if done.returncode == 0 else ""
    except (OSError, ValueError, subprocess.SubprocessError):
        return ""
