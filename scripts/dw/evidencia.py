"""MAIN-EVIDENCIA · ¿todo commit de origin/main entró con una completa verde sobre su árbol?

Solo lectura. Recorre `git log --first-parent <ref>` y cruza el árbol (`%T`) de cada
commit con el libro del gate, leído por `gate._filas_gate` (único lector). Evidencia es
una fila verde del juez único (`gate.verde`, que ya descuenta el trinquete) de nivel
completa y con ese mismo `tree`. Una selección no cuenta.
"""
from __future__ import annotations

from . import gate, nucleo


def tiene_evidencia(filas: list, arbol: str) -> bool:
    return any(f.get("tree") == arbol and gate.verde(f) and f.get("modo", "completa") == "completa"
               for f in filas)


def sin_evidencia(project: str, filas: list, ref: str = "origin/main", desde: str | None = None) -> list:
    """[(sha, árbol, asunto)] de los commits de `ref` sin completa verde sobre su árbol."""
    orden = ["log", "--first-parent", "--format=%H\t%T\t%s", ref]
    if desde:
        # una fecha sola toma la hora actual: «2026-11-28» pasaría a ser «desde ahora»
        orden.insert(2, "--since=" + (desde + " 00:00" if len(desde) == 10 else desde))
    salida = nucleo.git(project, *orden)
    commits = [l.split("\t", 2) for l in salida.splitlines() if l]
    return [tuple(c) for c in commits if not tiene_evidencia(filas, c[1])]


def main(argv: list[str], project: str = ".", ref: str = "origin/main") -> int:
    desde = argv[argv.index("--desde") + 1] if "--desde" in argv else None
    faltan = sin_evidencia(project, gate._filas_gate(project), ref=ref, desde=desde)
    for sha, arbol, asunto in faltan:
        print(f"{sha[:8]} {arbol[:8]} {asunto}")
    print(f"{len(faltan)} commits sin evidencia")
    return 1 if faltan else 0
