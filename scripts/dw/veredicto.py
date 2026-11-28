"""VEREDICTO-POR-ARBOL · una sola pregunta antes de encolar: ¿qué veredicto tiene este árbol?

Primitiva común del núcleo. Entrega, registro y merge llaman a `vigente` antes de
`gate_cola.encolar`; con veredicto que alcanza para el paso no se encola. No define
criterio propio: lee el libro por `gate._filas_gate` y juzga con `gate.verde` y
`repite.rojo_real`. Una fila `cache`, `interrumpido` o `tope` no es veredicto.
"""
from __future__ import annotations

from . import gate, repite


def de_filas(filas: list, tree: str) -> dict | None:
    """Último veredicto real sobre `tree` en `filas`; None si no hay.

    Gana la última fila, salvo que un verde de selección no limpia un rojo
    anterior (solo lo limpia una completa: GATE-NO-REPITE)."""
    sel = None
    for f in reversed(filas):
        if f.get("tree") != tree:
            continue
        if gate.verde(f):
            resultado = "verde"
            nivel = "seleccion" if f.get("modo") == "incremental" else "completa"
        elif repite.rojo_real(f):
            resultado = "rojo"
            nivel = "completa" if f.get("modo") == "completa" else "seleccion"
        else:
            continue
        v = {"resultado": resultado, "nivel": nivel, "modulos": f.get("modulos") or [],
             "base": f.get("gate_base") or f.get("base"), "sha": f.get("sha"),
             "inicio": f.get("inicio"), "fallos": f.get("fallos") or [], "fila": f}
        if resultado == "verde" and nivel == "seleccion":
            sel = sel or v  # solo vale si no hay rojo más atrás
            continue
        return v
    return sel


def veredicto(project: str, tree: str) -> dict | None:
    """La última fila con veredicto real para ese árbol, o None."""
    return de_filas(gate._filas_gate(project), tree)


def vigente(project: str, tree: str, nivel: str) -> dict | None:
    """El veredicto si alcanza para `nivel`: verde completa vale para ambos, verde
    selección solo para selección, un rojo vale para los dos."""
    v = veredicto(project, tree)
    if v is None:
        return None
    if v["resultado"] == "verde" and nivel == "completa" and v["nivel"] != "completa":
        return None
    return v
