"""Layer-0 install primitives, thin bridge over the relay binary (RUST-56).

The shared logic (skill path, project mode, entry freshness) lives here;
`dist/install.py` re-exports it and registers its two generating operations.
Decisions moved to the binary (`skill.*` ops over `core/rust_puente.py`):
what stays in Python is the runtime it owns (paths, `sys.modules`, env,
file reads) plus gathering the inputs and applying the effects.
"""
from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

from core import paths as _paths
from core import rust_puente as _puente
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
    """Folder of the installed skill (the one stubs load at runtime)."""
    return _paths.skill_dir()


def modo(project) -> str:
    """How this project runs ("binario" or "codigo", DIST-MODO)."""
    return modo_relay(str(project))


def _responder(op: str, carga: dict) -> dict:
    """One binary call: serialize, call, deserialize (no logic)."""
    carga = dict(carga)
    carga["op"] = op
    return _puente.llamar("motor", carga)


def entrada_vigente(relative: str, texto: str | None, content: str) -> bool:
    """Single point where an entry is compared against its canonical content."""
    respuesta = _responder("skill.vigentes", {
        "puntero": PUNTERO,
        "items": [{
            "texto": texto,
            "contenido": content,
            "es_proyecto": relative in _ENTRADAS_DEL_PROYECTO,
        }],
    })
    return bool(respuesta["vigentes"][0])


def entradas_vigentes(items) -> list:
    """Whole batch in one bridge call: [(relative, texto, content)] -> [bool]."""
    respuesta = _responder("skill.vigentes", {
        "puntero": PUNTERO,
        "items": [{
            "texto": texto,
            "contenido": content,
            "es_proyecto": relative in _ENTRADAS_DEL_PROYECTO,
        } for relative, texto, content in items],
    })
    return [bool(v) for v in respuesta["vigentes"]]


def cambio_ajeno(viejo: str, nuevo: str) -> bool:
    """Does the viejo..nuevo skill diff avoid every loaded module? Fail-closed."""
    raiz = skill_dir().resolve()
    cargados = set()
    for modulo in list(sys.modules.values()):
        try:
            cargados.add(Path(modulo.__file__).resolve().relative_to(raiz).as_posix())
        except (AttributeError, TypeError, ValueError):
            pass
    r = subprocess.run(["git", "-C", str(raiz), "diff", "--name-only", viejo, nuevo],
                       capture_output=True, text=True)
    respuesta = _responder("skill.cambio_ajeno", {
        "cargados": sorted(cargados),
        "diff": r.stdout if r.returncode == 0 else "",
        "ok": r.returncode == 0,
    })
    return bool(respuesta["ajeno"])


def _separar_rutas(crudo: str) -> list:
    """Split the value into paths without breaking the drive letter (E4, D-8)."""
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
    """Only the launcher local configuration authorizes the mode."""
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
    """Repo-relative path of the real source of an entry.

    ESTRUCTURA-ENTRADA-UNICA: without bridges at the scripts/ root, the source
    lives in its package per `core.layout`.
    """
    destino = _MODULES.get(name)
    return f"scripts/{destino[0]}/{destino[1]}.py" if destino else f"scripts/{name}.py"


def contenido_fuente(name: str) -> str | None:
    """Versioned source of the installed skill for entry `name`, or None."""
    try:
        return (skill_dir() / ruta_fuente(name)).read_text(encoding="utf-8")
    except OSError:
        return None


# The three generating/writing operations live in `dist.install` and register
# here: the upper one registers, the lower one only knows the signature.
_OPERACIONES = {}


def registrar_operaciones(instalar, entradas, entradas_plugins):
    """Register the `dist.install` writing operations."""
    _OPERACIONES.update(instalar=instalar, entries=entradas,
                        entradas_plugins=entradas_plugins)


def instalar(project, **kwargs):
    if "instalar" not in _OPERACIONES:
        raise LookupError("install op not registered (import install first)")
    return _OPERACIONES["instalar"](project, **kwargs)


def entries(modo="codigo", dir_adapters=None):
    if "entries" not in _OPERACIONES:
        raise LookupError("entries op not registered (import install first)")
    return _OPERACIONES["entries"](modo, dir_adapters)


def entradas_plugins():
    if "entradas_plugins" not in _OPERACIONES:
        raise LookupError("plugins op not registered (import install first)")
    return _OPERACIONES["entradas_plugins"]()
