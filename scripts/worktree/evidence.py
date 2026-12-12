"""MAIN-EVIDENCIA · ¿todo commit de origin/main entró con una completa verde sobre su árbol? (RUST-42, puente).

Misma API que antes; cada decisión pura llama al binario
(`relay gate_cola --payload-json`, op `evidencia.*`). El libro, el git y los
avisos se quedan aquí: son lectura y mecánica del llamador, no decisión.
"""
from __future__ import annotations

import os

from core import main as refmain

from core import rust_puente
from worktree import state as nucleo

GATES = "gates.jsonl"


def _filas_gate(project: str) -> list:
    """Filas del proyecto en gates.jsonl; único lector (solo lectura).

    Memo por ruta con (inodo, tamaño, mtime): sin cambios no abre; con append
    lee solo lo agregado; si se reemplaza o recorta, relee desde cero. Devuelve
    copias: un llamador que modifica una fila no ensucia el memo.
    """
    import copy
    import core.config as gestion
    import core.records as registros
    nombre = os.path.basename(os.path.abspath(project))
    raiz = gestion.raiz_gestion(project)
    ruta = os.path.join(raiz, ".sesiones", GATES)
    try:
        return [dict(copy.deepcopy(f), gestion=raiz) for f in registros.memoria(raiz, "gates").filas_jsonl()
                if f.get("proyecto") == nombre]
    except (OSError, ValueError):
        return []


def _intervalo_gate(fila: dict):
    """[inicio, inicio + duracion_s + espera_s] de una fila, o None si no se puede.

    El código viejo restaba la espera de una corrida que ya la excluía, así que
    `duracion_s` puede ser 0: sumar `espera_s` cubre la corrida y, cuando vale 0,
    es cota superior (falla hacia cerrado). Lo que distingue una fila nueva no
    es su fecha sino el campo `salida_por_hilo`, así que no hay corte de tiempo.
    """
    from datetime import datetime, timedelta
    inicio, dur = fila.get("inicio"), fila.get("duracion_s")
    if not inicio or dur is None:
        return None
    try:
        a = datetime.fromisoformat(inicio)
        return a, a + timedelta(seconds=float(dur) + float(fila.get("espera_s") or 0))
    except (ValueError, TypeError, OverflowError):
        return None


_COMPLETAS: dict = {}


def _completas(ruta: str):
    """Intervalos de las filas completas del libro, leídos una vez por versión.

    El libro se lee por la `Memoria` común de `registros` (sin cambios no abre;
    un append lee solo lo agregado) y los intervalos se recalculan solo si esa
    versión cambia. None si no se puede leer.
    """
    import core.records as registros
    gestion_dir = os.path.dirname(os.path.dirname(ruta))
    try:
        memo = registros.memoria(gestion_dir, "gates")  # la misma que `_filas_gate`
        todas = memo.filas_jsonl()
        os.stat(ruta)
    except (OSError, ValueError):
        return None
    version = (memo.ino, memo.mtime_ns, memo.offset)
    hit = _COMPLETAS.get(ruta)
    if hit and hit[0] == version:
        return hit[1]
    filas = [f for f in todas if f.get("modo") == "completa"]
    completas = []
    for otra in filas:
        iv = _intervalo_gate(otra)
        if iv:
            completas.append(((otra.get("sha"), otra.get("inicio")), iv[0], iv[1]))
    _COMPLETAS.clear()
    _COMPLETAS[ruta] = (version, completas)
    return completas


def _cruza_completa_pre_fix(fila: dict) -> bool:
    """¿Fila completa sin `salida_por_hilo` que cruza otra completa?

    Lee gates.jsonl (ruta que la fila conoce); nunca lo reescribe. La propia
    corrida se excluye por sha + inicio.
    """
    if fila.get("salida_por_hilo") or fila.get("modo") != "completa":
        return False
    intervalo = _intervalo_gate(fila)
    if intervalo is None:
        return False
    gestion_dir = fila.get("gestion")
    if not gestion_dir:
        return False
    completas = _completas(os.path.join(gestion_dir, ".sesiones", GATES))
    if completas is None:
        return False
    a, b = intervalo
    propia = (fila.get("sha"), fila.get("inicio"))
    return any(clave != propia and a <= fin and ini <= b for clave, ini, fin in completas)


def _verde_nativo(fila: dict) -> bool:
    """Único predicado de verde: sin resultados declarados, el conteo del JUnit manda."""
    return bool(rust_puente.llamar("gate", {"op": "veredicto.verde",
                                            "resultado": fila.get("resultado"),
                                            "sha": fila.get("sha"),
                                            "sin": fila.get("sin") or [],
                                            "modo": fila.get("modo", "completa"),
                                            "tiene_tests": "tests" in fila,
                                            "tests_nulo": fila.get("tests") is None,
                                            "cruza": _cruza_completa_pre_fix(fila)})["verde"])


def _verdes(filas: list) -> list:
    """Veredicto vigente por fila con el juez único (ya nativo): el pliegue no re-juzga."""
    return [bool(_verde_nativo(f)) for f in filas]


def verde_vigente(filas: list, arbol: str, nivel: str = "seleccion") -> dict | None:
    """La fila verde vigente del árbol (el último veredicto real es verde) o None;
    un verde de selección no vale para `completa`."""
    return rust_puente.llamar("gate_cola", {"op": "evidencia.current_green", "filas": filas,
                                            "verdes": _verdes(filas), "arbol": arbol,
                                            "nivel": nivel})["fila"]


def evidencia_verde(project: str, arbol: str, nivel: str = "seleccion") -> dict | None:
    """Fila verde vigente del árbol en el libro, o None. Reemplaza al antiguo `veredicto.vigente`."""
    return verde_vigente(_filas_gate(project), arbol, nivel)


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
    faltan = sin_evidencia(project, _filas_gate(project), ref=ref, desde=desde)
    for sha, arbol, asunto in faltan:
        print(f"{sha[:8]} {arbol[:8]} {asunto}")
    print(f"{len(faltan)} commits sin evidencia")
    return 1 if faltan else 0
