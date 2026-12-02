"""SUITE-RAPIDA-A: índice único del árbol de `scripts/` por proceso.

Los 7 candados globales recorrían el árbol cada uno (rglob + lectura +
parse por módulo). Este índice construye cada listado/lectura/parse UNA vez
por proceso y cada candado lo consulta; ningún assert cambia, solo la fuente
de los datos. Precedente: `arbol_real.py` (violaciones y listado memoizados).

Lo que memoiza (solo el árbol real; los temporales de cada test se siguen
recorriendo directos):
- `rutas_py()`: los `.py` bajo `scripts/` (sin `__pycache__`), ordenados.
- `texto_de(ruta)`: contenido UTF-8, una lectura por ruta.
- `arbol_de(ruta)`: `ast.parse` del texto, un parse por ruta.
- `deuda_capas()`: `capas.deuda(SCRIPTS)`, un cálculo por proceso.
- `violaciones()`: delega en `arbol_real.violaciones_reales` (la pasada
  compartida; no suma pasadas al conteo del presupuesto).
- `versionados()` / `texto_versionado(rel)`: el recorrido versionado de
  `Entradas` (todo el repo menos `.git`/generados/`scripts/tests/` y
  `scripts/estructura/`), una pasada por proceso.
- `stems_tests(patron)`: stems de `scripts/tests/<patron>` con un solo
  listado del directorio por proceso.
"""

from __future__ import annotations

import ast
import os
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
REPO = SCRIPTS.parent

_RUTAS_PY: list[Path] | None = None
_TEXTOS: dict[str, str] = {}
_ARBOLES: dict[str, ast.AST] = {}
_DEUDA = None
_VERSIONADOS: list[str] | None = None
_TEXTOS_VERSIONADOS: dict[str, str | None] = {}
_LISTA_TESTS: list[Path] | None = None


def rutas_py() -> list[Path]:
    """`.py` bajo `scripts/`, ordenados, listados una sola vez por proceso."""
    global _RUTAS_PY
    if _RUTAS_PY is None:
        _RUTAS_PY = sorted(
            (p for p in SCRIPTS.rglob("*.py") if "__pycache__" not in p.parts),
            key=lambda p: p.as_posix(),
        )
    return list(_RUTAS_PY)


def texto_de(ruta: Path | str) -> str:
    """Contenido UTF-8 de `ruta`, leído una sola vez por proceso."""
    clave = Path(ruta).as_posix()
    if clave not in _TEXTOS:
        _TEXTOS[clave] = Path(ruta).read_text(encoding="utf-8")
    return _TEXTOS[clave]


def arbol_de(ruta: Path | str) -> ast.AST:
    """AST de `ruta`, parseado una sola vez por proceso.

    `SyntaxError` se propaga igual que con `ast.parse` directo: cada
    llamador conserva su tratamiento (saltar o fallar).
    """
    clave = Path(ruta).as_posix()
    arbol = _ARBOLES.get(clave)
    if arbol is None:
        arbol = ast.parse(texto_de(ruta), filename=Path(ruta).as_posix())
        _ARBOLES[clave] = arbol
    return arbol


def deuda_capas():
    """`capas.deuda(SCRIPTS)`, calculada una sola vez por proceso."""
    global _DEUDA
    if _DEUDA is None:
        import capas

        _DEUDA = capas.deuda(SCRIPTS)
    return _DEUDA


def violaciones():
    """Violaciones del árbol real, sin sumar pasadas (delega en `arbol_real`)."""
    import arbol_real

    return arbol_real.violaciones_reales()


def conteo():
    """(lecturas, parseos, pasadas) de la pasada compartida."""
    import arbol_real

    return arbol_real.conteo()


def archivos(sufijo: str = "*.py") -> list[Path]:
    """Listado del árbol de una sola pasada (delega en `arbol_real`)."""
    import arbol_real

    return arbol_real.archivos(sufijo)


def versionados() -> list[str]:
    """Relativos versionados del repo (criterio de `Entradas`), una pasada.

    Equivale a `Entradas._versionados`: camina el repo excluyendo `.git`,
    `__pycache__`, `.codegraph` y `node_modules`, y deja fuera
    `scripts/tests/` y `scripts/estructura/`.
    """
    global _VERSIONADOS
    if _VERSIONADOS is None:
        relativos = []
        for raiz, directorios, ficheros in os.walk(REPO):
            directorios[:] = [
                d
                for d in directorios
                if d not in (".git", "__pycache__", ".codegraph", "node_modules")
            ]
            for nombre in ficheros:
                ruta = Path(raiz) / nombre
                relativo = ruta.relative_to(REPO).as_posix()
                if relativo.startswith("scripts/tests/") or relativo.startswith(
                    "scripts/estructura/"
                ):
                    continue
                relativos.append(relativo)
        _VERSIONADOS = sorted(relativos)
    return list(_VERSIONADOS)


def texto_versionado(relativo: str) -> str | None:
    """Texto de un versionado, o `None` si es binario/ilegible (criterio de `Entradas`)."""
    if relativo not in _TEXTOS_VERSIONADOS:
        try:
            _TEXTOS_VERSIONADOS[relativo] = (REPO / relativo).read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            _TEXTOS_VERSIONADOS[relativo] = None
    return _TEXTOS_VERSIONADOS[relativo]


def stems_tests(patron: str) -> list[str]:
    """Stems ordenados de `scripts/tests/<patron>` con un solo listado por proceso."""
    global _LISTA_TESTS
    if _LISTA_TESTS is None:
        _LISTA_TESTS = sorted(
            (p for p in HERE.iterdir() if p.is_file()), key=lambda p: p.name
        )
    import fnmatch

    return sorted(p.stem for p in _LISTA_TESTS if fnmatch.fnmatch(p.name, patron))
