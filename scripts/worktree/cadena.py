"""Cola anticipada del merge: arma F_1..F_n y empuja en orden (RUST-64).

Separado de `worktree/close.py` (REFACTOR-NO-CRECE en `frontera.txt`): el
cierre adelgazó a puente y esta orquestación de cadena vive aquí, mismo
paquete, sin aristas nuevas en `capas.txt`. `close.py` reexporta
`mergear_cadena` y `turno_fila`, así los dobles (`dw_cierre.*`) no cambian.
"""
from __future__ import annotations

import concurrent.futures
import contextlib
import time

import core.config as gestion
import core.thresholds as umbrales
import gate.queue as gate_cola
from gate import merge_row as fila_merge
from gate.runner import TopeExcedido
from worktree import merged_pr as pr_mergeada


@contextlib.contextmanager
def _etapa(etapas: dict | None, nombre: str):
    """Suma el tiempo real de esta etapa a `etapas`; con None no mide nada."""
    if etapas is None:
        yield
        return
    t0 = time.perf_counter()
    try:
        yield
    finally:
        etapas[nombre] = etapas.get(nombre, 0.0) + time.perf_counter() - t0


def _veredicto_cadena(puerta, fusion, base, number):
    """Puerta de una F: verde (True, "") o rojo atribuido (False, detalle).

    El tope excedido no es culpa de la PR: se propaga sin atribuir rojo.
    """
    try:
        puerta(fusion, base, number)
    except TopeExcedido:
        raise
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "rojo"
        return (False, detalle)
    return (True, "")


def mergear_cadena(project, pasos, *, ticket=None, etapas=None,
                   _puerta=None, _vista=None, _base=None,
                   _registrar=None, _listo=None):
    """Cola anticipada (§1–5): arma F_1..F_n sobre la base con `fila_merge.fusion`,
    corre las suites en paralelo (tope `gate_cola.concurrencia()`, sin otro tope)
    y empuja en orden bajo el candado (solo el empuje va dentro).

    `_registrar` publica cada F apenas se arma, antes de la suite: la fila de
    atrás puede armar sobre ella. `_listo` solo se consulta para empujar: si la
    fila de adelante salió roja, devuelve su base y se rearman las pendientes.

    Si F_j sale roja se descarta y se rearman y reprueban solo las k > j, sin la
    PR j; el rojo se le atribuye solo a ella. Si main avanza por fuera, la cadena
    se rearma desde la primera F. Devuelve (empujados, rojos): [(number, F)] y
    {number: detalle}. `pasos` es [(number, head, vista)].
    """
    from worktree import close as _cierre  # diferido: close importa este módulo
    puerta = _puerta or _cierre._puerta_por_defecto(project, ticket)
    ver_vista = _vista or pr_mergeada._vista_pr
    pendientes = list(pasos)
    with _etapa(etapas, "fetch"):
        base = _base if _base is not None else fila_merge.traer_main(project)
    empujados, rojos = [], {}
    while pendientes:
        cadena = fila_merge.armar_cadena(project, base, pendientes)
        if _registrar is not None:
            _registrar(cadena)  # F anticipada antes de la suite: la de atrás ya arma sobre ella
        with concurrent.futures.ThreadPoolExecutor(max_workers=gate_cola.concurrencia()) as pool:
            veredictos = list(pool.map(lambda args: _veredicto_cadena(puerta, *args),
                                       zip(cadena, [base, *cadena[:-1]],
                                           [n for n, _, _ in pendientes])))
        for (number, head, vista), fusion, (ok, detalle) in zip(
                list(pendientes), cadena, veredictos):
            if not ok:
                rojos[number] = detalle
                pendientes = [p for p in pendientes if p[0] != number]
                break
            if (ver_vista(project, number).get("headRefOid") or head) != head:
                raise ValueError(f"el head del PR #{number} cambió durante el gate; "
                                 "repite registrar-pr; no se mergeó")
            if _listo is not None and (nueva := _listo(base)) is not None and nueva != base:
                base = nueva  # la de adelante salió roja: rearmar sin ella y probar de nuevo
                break
            try:
                with _etapa(etapas, "merge"), fila_merge.candado(project):
                    fila_merge.empujar(project, fusion, base)
            except fila_merge.MainAvanzo:
                with _etapa(etapas, "fetch"):
                    nuevo = fila_merge.traer_main(project)
                if nuevo == base:
                    raise ValueError("main no avanzó tras el rechazo del push; no se mergeó")
                base = nuevo
                break
            base = fusion
            empujados.append((number, fusion))
            pendientes.pop(0)
    return empujados, rojos


def turno_fila(pedido: dict, base: str | None = None) -> str | None:
    """F de adelante apenas se arma; con `base`, None si ya empujó y entró.

    Si la fila de adelante salió roja o no cambia en `gate_tope_s` (umbral de
    configuración), devuelve la base sobre la que se rearma; None = main.
    """
    raiz = gestion.raiz_gestion(pedido["project"])
    tope = umbrales.leer(raiz).get("gate_tope_s", umbrales.POR_DEFECTO["gate_tope_s"])
    inicio = time.monotonic()
    while True:
        merges = sorted((p for p in gate_cola._leer(raiz) if p.get("tipo") == "merge"),
                        key=gate_cola._orden)
        idx = next((i for i, p in enumerate(merges) if p["id"] == pedido["id"]), 0)
        anterior = merges[idx - 1] if idx else None
        if anterior is None:
            return None
        if base is None:
            # TURNO-ROJO-A-MAIN / CLOSE-NO-CRECE: terminada sin empujar no hereda F muerta ni main viejo.
            if anterior.get("estado") != "corriendo" or anterior.get("fusion"):
                return (anterior["fusion"] if anterior.get("empujado")
                        or anterior.get("estado") == "corriendo" else None)
        else:
            if anterior.get("empujado") == base:
                return None
            if anterior.get("estado") != "corriendo":
                # TURNO-FILA-TERMINADA: terminada, solo obliga a rearmar si la cadena propia se armó sobre su F.
                return None if base != anterior.get("fusion") else anterior.get("base") or fila_merge.traer_main(pedido["project"])
        if time.monotonic() - inicio >= tope:
            return anterior.get("base") if base is None else (anterior.get("base") or fila_merge.traer_main(pedido["project"]))
        time.sleep(0.01)
