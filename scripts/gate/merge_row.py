"""FILA-MERGE-COLA-ANTICIPADA: la fila de merge por proyecto (RUST-42, puente).

Misma API que antes; cada decisión de estado llama al binario
(`relay gate_cola --payload-json`, op `fusion.*`). El empuje vive en
`relay dev_worktree fusionar`.
"""
from __future__ import annotations

from core import receipt_contract as _contrato
import json
import time

from core import rust_puente

CONFIRMACIONES = 6  # lecturas de GitHub tras el push
ESPERA_CONFIRMACION_S = 2.0


class Conflicto(ValueError):
    """La fusión con el main leído tiene conflictos de texto."""


def _vista(native: dict) -> dict:
    """Vista de la forja en forma Python (la del binario usa dueno/rama/titulo)."""
    return {
        "dueno": (native.get("headRepositoryOwner") or {}).get("login"),
        "rama": native.get("headRefName"),
        "titulo": (native.get("title") or "").strip() or None,
    }


def misma_fusion(project: str, a: str, b: str, main: str | None = None) -> bool:
    """Una aprobación sobre `a` vale para `b` si su fusión con main da el mismo
    árbol; conflicto o error, no. Fail-closed."""
    try:
        return bool(rust_puente.llamar("gate_cola", {"op": "fusion.same", "project": project,
                                                     "a": a, "b": b, "main": main})["misma"])
    except Exception:
        return False


def traer_main(project: str) -> str:
    """Trae origin/main y devuelve el commit leído (el M de la fila)."""
    salida = rust_puente.llamar("gate_cola", {"op": "fusion.bring_main", "project": project})
    if "error" in salida:
        raise ValueError(salida.get("mensaje") or salida)
    return salida["main"]


def fusion(project: str, main: str, head: str, number: int, vista: dict) -> str:
    """F: la fusión de `main` y `head` con el mensaje de GitHub. Conflicto → `Conflicto`."""
    _contrato.asegurar_driver_registros(project)
    salida = rust_puente.llamar("gate_cola", {"op": "fusion.build", "project": project,
                                              "main": main, "head": head, "numero": number,
                                              "vista": _vista(vista)})
    if salida.get("error") == "Conflicto":
        raise Conflicto(f"el PR #{number} atrasa origin/main con conflictos de texto: "
                        "no se tocó main ni la rama. Si el pedido no está en línea, reubícalo "
                        f"con `{_contrato.HERRAMIENTA} reubicar`; si está en línea, ponla al día con "
                        f"`{_contrato.HERRAMIENTA} linea sincronizar`; después vuelve a registrar el PR "
                        "y repite; no se mergeó")
    if "error" in salida:
        raise ValueError(salida.get("mensaje") or salida)
    return salida["fusion"]


def confirmar(project: str, number: int, vista_pr) -> None:
    """GitHub debe marcar la PR como mergeada tras el push; si no, error explícito."""
    vista: dict = {}
    for i in range(CONFIRMACIONES):
        vista = vista_pr(project, number)
        if vista.get("state") == "MERGED":
            return
        if i + 1 < CONFIRMACIONES:
            time.sleep(ESPERA_CONFIRMACION_S)
    raise ValueError(f"main avanzó con la fusión de la PR #{number} pero GitHub no la marcó mergeada: "
                     f"{json.dumps(vista)}; cuando GitHub la marque, `mergear` retoma el cierre")
