"""FILA-MERGE-COLA-ANTICIPADA: la fila de merge por proyecto (RUST-42, puente).

Misma API que antes; cada decisión de estado llama al binario
(`relay gate_cola --payload-json`, op `fusion.*`). El candado del proyecto
(file lock) se queda aquí: es mecánica del llamador, no decisión.
"""
from __future__ import annotations

import contextlib
import fcntl
import json
import os
import time

import core.config as gestion
from core import main as refmain
from core import receipt_contract as _contrato
from core import rust_puente

CONFIRMACIONES = 6  # lecturas de GitHub tras el push
ESPERA_CONFIRMACION_S = 2.0


class Conflicto(ValueError):
    """La fusión con el main leído tiene conflictos de texto."""


class MainAvanzo(ValueError):
    """El push fue rechazado porque main avanzó por fuera; la cadena se rearma."""


@contextlib.contextmanager
def candado(project: str):
    """Un solo merge a la vez por proyecto: `<gestion>/.sesiones/merge.lock`."""
    carpeta = os.path.join(gestion.raiz_gestion(project), ".sesiones")
    os.makedirs(carpeta, exist_ok=True)
    with open(os.path.join(carpeta, "merge.lock"), "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        yield


def _vista(native: dict) -> dict:
    """Vista de la forja en forma Python (la del binario usa dueno/rama/titulo)."""
    return {
        "dueno": (native.get("headRepositoryOwner") or {}).get("login"),
        "rama": native.get("headRefName"),
        "titulo": (native.get("title") or "").strip() or None,
    }


def _numero_de(motivo: str) -> int:
    try:
        return int(str(motivo).split("#", 1)[1].split()[0])
    except (IndexError, ValueError):
        return 0


def _fusion_temporal(project: str, main: str, head: str, motivo: str, *, mensaje: str | None = None) -> tuple:
    """(tree, commit) de la fusión head↔main, sin tocar índice ni worktree."""
    numero = _numero_de(motivo)
    texto = mensaje if mensaje is not None else f"fusion temporal: {motivo}"
    salida = rust_puente.llamar("gate_cola", {"op": "fusion.temporal", "project": project,
                                              "main": main, "head": head, "numero": numero,
                                              "mensaje": texto})
    if "error" in salida:
        raise ValueError(salida.get("mensaje") or salida)
    return salida["arbol"], salida["fusion"]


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


def _de_origin(project: str) -> str:
    return rust_puente.llamar("gate_cola", {"op": "origin.owner", "project": project})["dueno"]


def mensaje_fusion(project: str, number: int, vista: dict) -> str:
    """Conserva la forma que deja GitHub: «Merge pull request #N from <owner>/<rama>»."""
    dueno = ((vista.get("headRepositoryOwner") or {}).get("login")) or _de_origin(project)
    salida = rust_puente.llamar("gate_cola", {"op": "fusion.message", "dueno": dueno,
                                              "numero": number, "vista": _vista(vista)})
    return salida["mensaje"]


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


def armar_cadena(project, base, pasos):
    """F_1..F_n anticipada: F_k fusiona F_{k-1} (o `base` si k = 1) con head_k.

    Un solo punto de armado: reutiliza `fusion` (puente al binario por paso),
    sin segunda implementación. `pasos` es [(number, head, vista)];
    devuelve [F_1, .., F_n]. Conflicto en un paso alza `Conflicto` igual que
    la fusión simple, salvo el solape con la F de adelante
    (COLA-SIN-RECHAZO-POR-SOLAPE): si la primera fusión choca contra esa F
    que aún no mergeó, se prueba contra main. Si contra main también choca,
    sí rechaza; la cola decidirá luego si la de adelante entró o cayó y
    rearmará sobre el main que corresponda.
    """
    fusiones, anterior = [], base
    for indice, (number, head, vista) in enumerate(pasos):
        try:
            anterior = fusion(project, anterior, head, number, vista)
        except Conflicto as conflicto:
            if indice:  # F propia de la cadena: conflicto entre PRs, se mantiene
                raise
            try:
                main = traer_main(project)
            except ValueError:
                raise conflicto from None  # sin main leído, fail-closed
            if not main or main == anterior:
                raise  # la base ya era main: conflicto real, no solape
            anterior = fusion(project, main, head, number, vista)
        fusiones.append(anterior)
    return fusiones


def empujar(project: str, fusion_probada: str, main: str) -> None:
    """R1: push de F a la rama local de main, sin hooks. `MainAvanzo` si main se movió."""
    salida = rust_puente.llamar("gate_cola", {"op": "fusion.push", "project": project,
                                              "fusion": fusion_probada, "main": main})
    if salida.get("error") == "MainAvanzo":
        raise MainAvanzo(f"origin/main avanzó mientras se probaba {fusion_probada[:12]}")
    if "error" in salida:
        raise ValueError(salida.get("mensaje") or salida)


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
