"""Una sola pasada al árbol real para los tests globales.

FRONTERA-POR-CONTEO (G1, O1): los tests que miran el árbol real comparten
`violaciones_reales()`, que llama a `frontera.violaciones(RAIZ)` como máximo
una vez por proceso. Guarda también el conteo de lecturas y parseos de esa
pasada para que `test_cabe_en_el_presupuesto` mida trabajo, no reloj.
"""
from __future__ import annotations

import os
from collections import Counter
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
RAIZ = HERE.parents[1]

_resultado = None
_lecturas = None
_parses = None
_pasadas = 0
_ARCHIVOS = {}


def _pasar():
    global _resultado, _lecturas, _parses, _pasadas
    if _resultado is None:
        import gate.boundary as frontera
        lecturas, parses = Counter(), Counter()
        leer, parse = frontera._leer, frontera.ast.parse
        with patch.object(frontera, "_leer",
                          lambda p: lecturas.update([p]) or leer(p)), \
                patch.object(frontera.ast, "parse",
                             lambda src, *a, **k: parses.update([k.get("filename")])
                             or parse(src, *a, **k)):
            _resultado = frontera.violaciones(RAIZ)
        _lecturas, _parses = lecturas, parses
        _pasadas += 1
        if os.environ.get("DW_PARALELO_ACTIVO"):
            print("[metrica] arbol.pasadas=1", flush=True)
    return _resultado


def violaciones_reales():
    """Violaciones del árbol real, calculadas una sola vez por proceso."""
    return _pasar()


def conteo():
    """(lecturas, parseos, pasadas) de la pasada compartida."""
    _pasar()
    return _lecturas, _parses, _pasadas


def archivos(sufijo="*.py"):
    """Listado del árbol de una sola pasada, memoizado por sufijo y proceso."""
    if sufijo not in _ARCHIVOS:
        _ARCHIVOS[sufijo] = sorted(RAIZ.rglob(sufijo))
    return list(_ARCHIVOS[sufijo])
