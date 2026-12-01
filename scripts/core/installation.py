"""Primitivas de instalación en capa 0 (ESTRUCTURA-CORTE-CAPAS-ENTRADAS).

La lógica compartida (ruta de la skill, modo del proyecto, vigencia de entradas)
vive aquí; `dist/install.py` la reexporta y además inscribe sus dos operaciones
que generan/escriben archivos. Así worktree/gate/sweep no importan `dist/`.
"""
from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

from core import paths as _paths
from core.layout import ENTRADAS, MODULES as _MODULES
from core.config import modo_relay

PUNTERO = "Ver .agent-relay/README.md (agent-relay: skill, registro, ORG y FLUJO).\n"
_ENTRADAS_UNA_LINEA = {
    "AGENTS.md": PUNTERO,
    "CLAU" + "DE.md": PUNTERO,
    ".open" + "code/plugin/agent-relay.js": "export default {}; // " + PUNTERO,
}
_ENTRADAS_DEL_PROYECTO = ("AGENTS.md", "CLAU" + "DE.md")
MODULOS_FUENTE = ENTRADAS
_VALORES_BOOLEANOS = {"1", "true", "sí", "si", "yes", "on"}


def skill_dir() -> Path:
    """Carpeta de la skill instalada (la que cargan los stubs en runtime)."""
    return _paths.skill_dir()


def modo(project) -> str:
    """Cómo corre este proyecto ("binario" o "codigo", DIST-MODO)."""
    return modo_relay(str(project))


def entrada_vigente(relative: str, texto: str | None, content: str) -> bool:
    """Único punto donde una entrada se compara con su contenido canónico."""
    if texto is None:
        return False
    if relative in _ENTRADAS_DEL_PROYECTO:
        return any(linea.strip() == PUNTERO.strip() for linea in texto.splitlines())
    return texto.strip() == content.strip()


def cambio_ajeno(viejo: str, nuevo: str) -> bool:
    """¿El diff viejo..nuevo de la skill evita todo módulo cargado? Fail-closed."""
    raiz = skill_dir().resolve()
    cargados = set()
    for modulo in list(sys.modules.values()):
        try:
            cargados.add(Path(modulo.__file__).resolve().relative_to(raiz).as_posix())
        except (AttributeError, TypeError, ValueError):
            pass
    r = subprocess.run(["git", "-C", str(raiz), "diff", "--name-only", viejo, nuevo],
                       capture_output=True, text=True)
    return r.returncode == 0 and not cargados & set(r.stdout.split())


def _separar_rutas(crudo: str) -> list:
    """Parte el valor en rutas sin romper la letra de unidad (E4, D-8)."""
    partes, actual = [], ""
    for i, c in enumerate(crudo):
        if c in ",;\n":
            partes.append(actual)
            actual = ""
        elif c == ":":
            nucleo = actual.lstrip(" \t\"'")
            if (len(nucleo) == 1 and nucleo.isalpha()
                    and i + 1 < len(crudo) and crudo[i + 1] in "\\/"):
                actual += c
            else:
                partes.append(actual)
                actual = ""
        else:
            actual += c
    partes.append(actual)
    return partes


def modo_auto_hospedado(project) -> bool:
    """Solo autoriza el modo la configuración local del lanzador."""
    try:
        esperado = str(Path(project).resolve())
    except OSError:
        return False
    crudo = os.environ.get("SCRUM_SELF_HOSTED", "")
    for parte in _separar_rutas(crudo):
        token = parte.strip().strip("\"'")
        if not token or token.lower() in _VALORES_BOOLEANOS:
            continue
        try:
            candidato = str(Path(token).expanduser().resolve())
        except OSError:
            continue
        if candidato == esperado:
            return True
    return False


def ruta_fuente(name: str) -> str:
    """Ruta relativa al repo de la fuente real de una entrada (`inbox` → scripts/messaging/mailbox.py).

    ESTRUCTURA-ENTRADA-UNICA: sin puentes en la raíz de scripts/, la fuente vive en
    su paquete según `core.layout`.
    """
    destino = _MODULES.get(name)
    return f"scripts/{destino[0]}/{destino[1]}.py" if destino else f"scripts/{name}.py"


def contenido_fuente(name: str) -> str | None:
    """Fuente versionada de la skill instalada para la entrada `name`, o None."""
    try:
        return (skill_dir() / ruta_fuente(name)).read_text(encoding="utf-8")
    except OSError:
        return None


# Las tres operaciones que generan/escriben quedan en `dist.install` y se
# inscriben aquí: el de arriba se registra, el de abajo solo conoce la firma.
_OPERACIONES = {}


def registrar_operaciones(instalar, entradas, entradas_plugins):
    """Inscribe las operaciones de escritura de `dist.install`."""
    _OPERACIONES.update(instalar=instalar, entries=entradas,
                        entradas_plugins=entradas_plugins)


def instalar(project, **kwargs):
    if "instalar" not in _OPERACIONES:
        raise LookupError("instalación no registrada (falta importar install)")
    return _OPERACIONES["instalar"](project, **kwargs)


def entries(modo="codigo", adapters_dir=None):
    if "entries" not in _OPERACIONES:
        raise LookupError("entradas no registradas (falta importar install)")
    return _OPERACIONES["entries"](modo, adapters_dir)


def entradas_plugins():
    if "entradas_plugins" not in _OPERACIONES:
        raise LookupError("plugins no registrados (falta importar install)")
    return _OPERACIONES["entradas_plugins"]()
