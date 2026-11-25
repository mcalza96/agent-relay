#!/usr/bin/env python3
"""Derivados de `## Files`: tests que importan un módulo declarado en Files.

FILES-DERIVADOS: `registrar-pr` acepta un archivo bajo `scripts/tests/` fuera de
los `## Files` cuando su AST importa un módulo cuyo archivo sí está declarado.
El chokepoint vive aparte para que `scripts/dw/registro.py` no pase de 1000
líneas. Fail-closed: un blob que no se lee o no se parsea no exime al archivo.
"""
from __future__ import annotations

import ast

_RAIZ_TESTS = "scripts/tests/"


def _modulo_de(declarado: str) -> str | None:
    """Nombre importable de una entrada de `## Files`, o None si no es Python."""
    declarado = declarado.removeprefix("./")
    if declarado.endswith("/"):
        if not declarado.startswith("scripts/"):
            return None
        return declarado[len("scripts/"):].rstrip("/").replace("/", ".") or None
    if not declarado.startswith("scripts/") or not declarado.endswith(".py"):
        return None
    return declarado[len("scripts/"):-3].replace("/", ".")


def _imports(codigo: str) -> set[str]:
    """Nombres de módulo que importa el código, en la forma que ve `## Files`."""
    arbol = ast.parse(codigo)
    nombres: set[str] = set()
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Import):
            nombres.update(a.name for a in nodo.names)
        elif isinstance(nodo, ast.ImportFrom) and nodo.module:
            nombres.add(nodo.module)
            nombres.update(f"{nodo.module}.{a.name}" for a in nodo.names)
    return {n.removeprefix("scripts.") for n in nombres}


def derivados(cambios, declarados, cubre, leer) -> list[str]:
    """Tests del diff fuera de Files que importan un módulo declarado en Files.

    `cubre(declarado, cambio)` es el mismo comparador de FILES-EN-DIFF;
    `leer(ruta)` devuelve el blob del archivo en el head (falla cerrado).
    """
    modulos = {m for d in declarados if (m := _modulo_de(d))}
    if not modulos:
        return []
    resultado: list[str] = []
    for ruta in sorted(cambios):
        if not ruta.startswith(_RAIZ_TESTS) or not ruta.endswith(".py"):
            continue
        if any(cubre(d, ruta) for d in declarados):
            continue
        try:
            nombres = _imports(leer(ruta))
        except (OSError, ValueError, SyntaxError, UnicodeError):
            continue
        if any(n == m or n.startswith(m + ".")
               for n in nombres for m in modulos):
            resultado.append(ruta)
    return resultado
