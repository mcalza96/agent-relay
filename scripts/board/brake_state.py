"""REGISTRO-FRENO-CON-SALIDA: un solo veredicto para el freno de registro.

Puente fino (RUST-70): `status.frenar` y `status.sin_retroceso` delegan aquí.
Los dos lados se intentan siempre (orquestación local, con las primitivas de
`status` doblables por nombre); cada fallo se clasifica en un punto. La
clasificación (pasajero o no) se queda aquí — las excepciones no cruzan el
JSON — y el veredicto lo decide el binario (`status.veredicto`).
"""
from __future__ import annotations

import os
import subprocess
import tempfile

from core import rust_puente as _puente  # noqa: E402 RUST-70: el freno decide en el binario

# Literal atado a `gate_cola.SIN_VEREDICTO` por candado: este módulo no importa
# la cola (la capa board no puede subir a gate y no se agrega arista).
SIN_VEREDICTO = "sin veredicto"
PREFIJO = "ESTADO-SIN-RETROCESO"
PREFIJO_ERROR = PREFIJO + "-ERROR (infraestructura)"


def _causa(exc: BaseException) -> str:
    """La última línea del error: donde está la causa, no el traceback completo."""
    lineas = [linea.strip() for linea in str(exc).splitlines() if linea.strip()]
    return lineas[-1] if lineas else type(exc).__name__


def _pasajero(exc: BaseException | None) -> bool:
    """Timeout del hijo, `git archive` caído u `OSError`: reintento de la cola."""
    return isinstance(exc, (subprocess.TimeoutExpired,
                            subprocess.CalledProcessError, OSError))


def _lado(exc: BaseException | None) -> dict | None:
    """Un lado del freno como dato: las excepciones no cruzan el JSON."""
    if exc is None:
        return None
    return {"pasajero": _pasajero(exc), "mensaje": _causa(exc)}


def veredicto(*, error_main: BaseException | None, error_head: BaseException | None,
              nota_base: str, retrocedidos: list[str], estado_ok: str) -> tuple[str, str]:
    """Único punto que decide `(estado, nota)` del freno.

    Puente fino (RUST-70): aquí solo se clasifica cada lado; el veredicto
    vive en el binario.
    """
    respuesta = _puente.llamar("status", {"op": "status.veredicto",
                                          "err_main": _lado(error_main),
                                          "err_head": _lado(error_head),
                                          "nota_base": nota_base,
                                          "retrocedidos": list(retrocedidos),
                                          "estado_ok": estado_ok})
    return respuesta["estado"], respuesta["nota"]


def revisar(project: str, head: str, root: str, *, main_ref: str,
            estado_ok: str | None, deps) -> dict:
    """Materializa los dos lados, captura cada fallo y devuelve la fila del gate.

    `deps` trae las primitivas de `status` como callable público: este módulo no
    nombra privados ajenos y los tests pueden doblarlos en un solo punto.
    """
    gr, root = deps.gestion_de_root(root)
    tickets = deps.tickets_sin_pedido_vivo(gr, root)
    r = {"comparados": len(tickets), "retrocedidos": [], "omitido": None,
         "estado_ok": (estado_ok or "").strip()}
    error_main = error_head = None
    estados_main, estados_head = {}, {}
    if tickets:
        if not os.path.exists(os.path.join(project, ".git")):
            r["comparados"], r["omitido"] = 0, f"{project} no es repo git; se omite"
        else:
            with tempfile.TemporaryDirectory(prefix="status-sin-retroceso-") as tmp:
                try:
                    codigo_main = deps.codigo_ref(
                        project, main_ref, os.path.join(tmp, deps.nombre_main))
                except Exception as exc:  # git archive de main caído
                    error_main = exc
                if error_main is not None:
                    # main falló, pero el head se intenta igual: los dos lados
                    # siempre se intentan, con el mismo orden y árbol temporal.
                    try:
                        codigo_head = deps.codigo_ref(
                            project, head, os.path.join(tmp, "head"))
                        estados_head = deps.derivar_en(
                            codigo_head, gr, root, tickets)
                    except Exception as exc:
                        error_head = exc
                elif not deps.tiene_comando(codigo_main):
                    r["comparados"], r["omitido"] = 0, (
                        f"{main_ref} no trae status.py sin-retroceso (primera vez)")
                else:
                    try:
                        estados_main = deps.derivar_en(
                            codigo_main, gr, root, tickets)
                    except Exception as exc:
                        error_main = exc
                    try:
                        codigo_head = deps.codigo_ref(
                            project, head, os.path.join(tmp, "head"))
                    except Exception as exc:
                        error_head = exc
                    if error_head is None:
                        try:
                            estados_head = deps.derivar_en(
                                codigo_head, gr, root, tickets)
                        except Exception as exc:
                            error_head = exc
    # Solo hay retroceso si AMBOS lados derivaron: un head caído no es un
    # estado del head, así que no puede imprimirse como RETROCESO en la CLI.
    r["retrocedidos"] = ([t for t in tickets if estados_main.get(t) == "closed"
                          and estados_head.get(t) != "closed"]
                         if error_main is None and error_head is None else [])
    nota_base = deps.nota_revision(r)
    r["estado"], r["nota"] = veredicto(
        error_main=error_main, error_head=error_head, nota_base=nota_base,
        retrocedidos=r["retrocedidos"], estado_ok=r["estado_ok"])
    r["rojo"] = r["estado"] == "rojo"
    return r
