#!/usr/bin/env python3
"""REGISTRO-FRENO-CON-SALIDA: veredicto único del freno ESTADO-SIN-RETROCESO.

`status.frenar` y `status.sin_retroceso` solo delegan aquí. Los dos lados se
intentan siempre y se capturan por separado: la clasificación vive en
`_clasificar` y `veredicto_freno` es el único punto que decide `(estado, nota)`.

Enmienda R1 (M-1271, opción A): main no deriva y el head sí da `rojo` firmable
con el ack `--estado-ok`; solo si ambos lados caen queda `error`. Lo pasajero
se atiende antes (punto 4) y se reencola. La nota pasajera lleva el literal
`sin veredicto` para que `gate_transitorio` lo pase a `interrumpido`. Este
módulo NO importa `gate_transitorio` (sin arista nueva de capas): el texto se
ata por test en `tests/test_registro_freno_con_salida.py`.
"""
from __future__ import annotations

import os
import subprocess
import tempfile

DERIVO = "derivo"
PASAJERO = "pasajero"
DETERMINISTA = "determinista"
SIN_VEREDICTO = "sin veredicto"
_ERROR = "ESTADO-SIN-RETROCESO-ERROR (infraestructura):"
_ROJO = "ESTADO-SIN-RETROCESO:"


def _clasificar(exc: BaseException) -> str:
    """Único punto de clasificación: timeout, git caído y OSError son pasajeros."""
    if isinstance(exc, (subprocess.TimeoutExpired, subprocess.CalledProcessError, OSError)):
        return PASAJERO
    return DETERMINISTA


def _causa(exc: BaseException) -> str:
    """Última línea: el traceback del hijo guarda la causa al final."""
    return (str(exc).strip().splitlines() or ["(sin causa)"])[-1]


def _fallo(exc: BaseException) -> dict:
    return {"clase": _clasificar(exc), "causa": _causa(exc)}


def _materializar(project: str, ref: str, destino: str) -> tuple[str | None, dict | None]:
    import status  # perezoso: reusa los dobles de `status` y evita el ciclo
    try:
        return status._codigo_ref(project, ref, destino), None
    except Exception as exc:
        return None, _fallo(exc)


def _derivar(codigo: str, gr: str, root: str, tickets: list[str]) -> dict:
    import status
    try:
        return {"clase": DERIVO, "estados": status._derivar_en(codigo, gr, root, tickets)}
    except Exception as exc:
        return _fallo(exc)


def veredicto_freno(main: dict, head: dict, fila: dict) -> tuple[str, str]:
    """Único punto que decide `(ok|rojo|error, nota)` según la tabla del ticket."""
    if fila["omitido"]:
        return "ok", fila["nota"]
    lados = {"main": main, "head": head}
    pasajeros = [(lado, lados[lado]["causa"]) for lado in ("main", "head")
                 if lados[lado]["clase"] == PASAJERO]
    if pasajeros:  # punto 4: sin veredicto, antes que cualquier determinista
        partes = []
        if main["clase"] == DETERMINISTA:
            partes.append(f"main no deriva: {main['causa']}")
        partes += [f"{lado} falló pasajero: {causa}" for lado, causa in pasajeros]
        return "error", f"{_ERROR} {SIN_VEREDICTO}: " + "; ".join(partes)
    if main["clase"] == DETERMINISTA:
        if head["clase"] == DETERMINISTA:  # punto 6: sin cambios
            return "error", (f"{_ERROR} main no deriva: {main['causa']}"
                             f"; head tampoco: {head['causa']}")
        # Enmienda R1 (opción A): sin línea base, firma del PO con ack.
        base = f"{_ROJO} sin línea base: main no deriva ({main['causa']})"
        if fila["estado_ok"]:
            return "ok", f"{base}; estado-ok={fila['estado_ok']}"
        return "rojo", f"{base}; repite con --estado-ok del PO"
    if head["clase"] == DETERMINISTA:
        return "rojo", f"{_ROJO} el head no deriva: {head['causa']}"
    if fila["rojo"]:
        return "rojo", fila["nota"] + ": repite con --estado-ok del PO"
    return "ok", fila["nota"]


def sin_retroceso(project: str, head: str, root: str, *,
                  main_ref: str = "origin/main", estado_ok: str | None = None) -> dict:
    """Compara las dos derivaciones sobre la misma foto; devuelve la fila del gate."""
    import status
    gr, root = status._gestion_de_root(root)
    tickets = status._tickets_sin_pedido_vivo(gr, root)
    r = {"comparados": len(tickets), "retrocedidos": [], "omitido": None,
         "estado_ok": (estado_ok or "").strip(), "rojo": False}
    main, head_r = {"clase": DERIVO, "estados": {}}, {"clase": DERIVO, "estados": {}}
    if not tickets:
        r["nota"] = status._nota_revision(r)
    elif not os.path.exists(os.path.join(project, ".git")):
        r["comparados"], r["omitido"] = 0, f"{project} no es repo git; se omite"
        r["nota"] = status._nota_revision(r)
    else:
        with tempfile.TemporaryDirectory(prefix="status-sin-retroceso-") as tmp:
            codigo_main, fallo_main = _materializar(project, main_ref,
                                                    os.path.join(tmp, "main"))
            if fallo_main is None and not status._tiene_comando(codigo_main):
                r["comparados"], r["omitido"] = 0, (f"{main_ref} no trae status.py "
                                                   "sin-retroceso (primera vez)")
                r["nota"] = status._nota_revision(r)
            else:
                codigo_head, fallo_head = _materializar(project, head,
                                                        os.path.join(tmp, "head"))
                main = fallo_main or _derivar(codigo_main, gr, root, tickets)
                head_r = fallo_head or _derivar(codigo_head, gr, root, tickets)
        if main["clase"] == DERIVO and head_r["clase"] == DERIVO:
            r["retrocedidos"] = [t for t in tickets
                                 if main["estados"].get(t) == "closed"
                                 and head_r["estados"].get(t) != "closed"]
            r["nota"] = status._nota_revision(r)
            r["rojo"] = bool(r["retrocedidos"]) and not r["estado_ok"]
    r["estado"], r["nota"] = veredicto_freno(main, head_r, r)
    return r


def frenar(project: str, head: str, root: str, main_ref: str,
           estado_ok: str | None) -> tuple[str, str]:
    """`(ok|rojo|error, nota)` para la fila del gate; concentra el freno y su ack."""
    try:
        r = sin_retroceso(project, head, root, main_ref=main_ref, estado_ok=estado_ok)
    except Exception as exc:  # fallo fuera de los dos lados: fail-closed
        return "error", f"{_ERROR} {_causa(exc)}"
    return r["estado"], r["nota"]
