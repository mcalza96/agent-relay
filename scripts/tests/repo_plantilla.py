"""QTEST-6 paso 2: plantilla de repo base por familia de fixtures.

El repo base (git init + commit + bare origin + push + install) se construye UNA
vez por familia (`base_plantilla`) y cada test lo COPIA (`copiar_plantilla`) en vez
de correr ~10 subprocesos git en su setUp. Las rutas absolutas que el repo
hereda de la plantilla (.git/config, remote del bare) se reescriben con
`reescribir_ruta`, sin subprocesos.

`git_subcomandos_en` corre una función con `subprocess.run` espiado y devuelve
los argv git invocados: es el candado (setUp no debe hacer git init por test).
"""
import shutil
import subprocess
import tempfile
import unittest.mock as mock
from pathlib import Path

_PLANTILLAS = {}  # nombre -> TemporaryDirectory (vive hasta el fin del proceso)


def base_plantilla(nombre, construir):
    """Devuelve el dir raíz (resuelto) de la plantilla `nombre`.

    La primera vez la construye con `construir(path)`; después reusa la misma.
    `construir` debe dejar el mismo estado que el setUp viejo dejaba por test.
    """
    tmp = _PLANTILLAS.get(nombre)
    if tmp is None:
        tmp = tempfile.TemporaryDirectory(prefix=f"plantilla-{nombre}-")
        raiz = Path(tmp.name).resolve()
        construir(raiz)
        _PLANTILLAS[nombre] = tmp
    return Path(tmp.name).resolve()


def copiar_plantilla(template, destino):
    """Copia el repo plantilla ya construido a un dir de test fresco."""
    shutil.copytree(template, destino, symlinks=True, dirs_exist_ok=True)


def reescribir_ruta(archivo, vieja, nueva):
    """Reemplaza la ruta de la plantilla por la del test en un archivo de texto."""
    p = Path(archivo)
    texto = p.read_text(encoding="utf-8")
    fijo = texto.replace(str(vieja), str(nueva))
    if fijo != texto:
        p.write_text(fijo, encoding="utf-8")


def git_subcomandos_en(func, *args, **kwargs):
    """Corre `func` y devuelve los argv que empiezan con `git` (candado)."""
    real = subprocess.run
    vistos = []

    def espia(*a, **k):
        if a and isinstance(a[0], list) and a[0][:1] == ["git"]:
            vistos.append(list(a[0]))
        return real(*a, **k)

    with mock.patch.object(subprocess, "run", side_effect=espia):
        func(*args, **kwargs)
    return vistos
