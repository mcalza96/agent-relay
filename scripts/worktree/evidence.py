"""MAIN-EVIDENCIA · ¿todo commit de origin/main entró con una completa verde sobre su árbol? (RUST-42, puente).

Misma API que antes; cada decisión pura llama al binario
(`relay gate_cola --payload-json`, op `evidencia.*`). El libro, el git y los
avisos se quedan aquí: son lectura y mecánica del llamador, no decisión.
"""
from __future__ import annotations

from core import main as refmain

from core import rust_puente
from gate import runner as gate; from worktree import state as nucleo


def _verdes(filas: list) -> list:
    """Veredicto vigente por fila con el juez único (ya nativo): el pliegue no re-juzga."""
    return [bool(gate.verde(f)) for f in filas]


def verde_vigente(filas: list, arbol: str, nivel: str = "seleccion") -> dict | None:
    """La fila verde vigente del árbol (el último veredicto real es verde) o None;
    un verde de selección no vale para `completa`."""
    return rust_puente.llamar("gate_cola", {"op": "evidencia.current_green", "filas": filas,
                                            "verdes": _verdes(filas), "arbol": arbol,
                                            "nivel": nivel})["fila"]


def evidencia_verde(project: str, arbol: str, nivel: str = "seleccion") -> dict | None:
    """Fila verde vigente del árbol en el libro, o None. Reemplaza al antiguo `veredicto.vigente`."""
    return verde_vigente(gate._filas_gate(project), arbol, nivel)


def sin_evidencia(project: str, filas: list, ref: str = refmain.REMOTO, desde: str | None = None) -> list:
    """[(sha, árbol, asunto)] de los commits de `ref` sin completa verde sobre su árbol."""
    orden = ["log", "--first-parent", "--format=%H\t%T\t%s", ref]
    if desde:
        # una fecha sola toma la hora actual: «2026-11-28» pasaría a ser «desde ahora»
        orden.insert(2, "--since=" + (desde + " 00:00" if len(desde) == 10 else desde))
    salida = nucleo.git(project, *orden)
    commits = [l.split("\t", 2) for l in salida.splitlines() if l]
    verdes = _verdes(filas)
    faltan = []
    for sha, arbol, asunto in commits:
        tiene = rust_puente.llamar("gate_cola", {"op": "evidencia.has_evidence", "filas": filas,
                                                 "verdes": verdes, "arbol": arbol})["tiene"]
        if not tiene:
            faltan.append((sha, arbol, asunto))
    return faltan


def main(argv: list[str], project: str = ".", ref: str = refmain.REMOTO) -> int:
    desde = argv[argv.index("--desde") + 1] if "--desde" in argv else None
    faltan = sin_evidencia(project, gate._filas_gate(project), ref=ref, desde=desde)
    for sha, arbol, asunto in faltan:
        print(f"{sha[:8]} {arbol[:8]} {asunto}")
    print(f"{len(faltan)} commits sin evidencia")
    return 1 if faltan else 0
