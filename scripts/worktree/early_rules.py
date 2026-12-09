"""Reglas tempranas de `entregar`: prefirma y `gate_reglas` en sincronia.

El dev sigue en su worktree: un rojo aqui rechaza la entrega con el literal
antes de encolar el gate o de completar por evidencia verde, sin recibo.
"""
from __future__ import annotations

import re
import shlex
import subprocess

from core import receipt_contract as _contrato
from worktree import prefirma as _prefirma

# Default de `reglas_entrega_s` (RUST-93B1): lo fija el binario.
_TOPE_REGLAS_DEFECTO = 120.0

SUFIJO = "corrige en este worktree, haz commit y vuelve a entregar; no es una ronda nueva"
ULTIMAS_LINEAS = 20


def _comando_reglas(project: str) -> str | None:
    """Comando `gate_reglas` del proyecto, o None si no esta declarado."""
    try:
        datos = _contrato.leer(project)
    except (OSError, ValueError):
        return None
    valor = datos.get("gate_reglas") if isinstance(datos, dict) else None
    if isinstance(valor, str) and valor.strip():
        return valor
    return None


def _tope_reglas(project: str) -> float:
    """Tope en segundos para las reglas (RUST-93B1): lo resuelve el binario."""
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {"op": "worktree.topes", "base": project})
    valor = (respuesta.get("topes") or {}).get("reglas_entrega_s")
    if isinstance(valor, bool) or not isinstance(valor, (int, float)) or valor <= 0:
        return _TOPE_REGLAS_DEFECTO
    return float(valor)


def exigir(entry: dict, sha: str) -> None:
    """Corre prefirma y `gate_reglas` sobre el commit; rechaza con el literal.

    Levanta ValueError con que regla fallo y el sufijo cuando corresponde.
    Los avisos de prefirma no rechazan: se imprimen para justificar el reporte.
    """
    project = entry.get("project")
    base = entry.get("base")
    if project and base:
        resultado = _prefirma.chequear(project, base, sha)
        avisos = list(resultado.get("avisos", ()))
        for aviso in avisos:
            print(aviso)
        devoluciones = list(resultado.get("devoluciones", ()))
        if devoluciones:
            detalle = "; ".join(devoluciones[:5])
            raise ValueError(f"entrega rechazada: prefirma en rojo: {detalle}. {SUFIJO}")
    if not project:
        return
    comando = _comando_reglas(project)
    if comando is None:
        return
    tope = _tope_reglas(project)
    argv = shlex.split(comando)
    cwd = entry.get("directory") or project
    try:
        hecho = subprocess.run(argv, cwd=cwd, capture_output=True,
                               text=True, errors="replace", timeout=tope)
    except subprocess.TimeoutExpired:
        raise ValueError(f"entrega rechazada: reglas excedieron el tope de {tope:g} s. {SUFIJO}") from None
    except OSError as exc:
        raise ValueError(f"entrega rechazada: reglas no corrieron ({exc}). {SUFIJO}") from None
    if hecho.returncode != 0:
        salida = (hecho.stdout or "") + (hecho.stderr or "")
        cola = "\n".join([linea for linea in salida.splitlines() if linea.strip()][-ULTIMAS_LINEAS:])
        error = ValueError(f"entrega rechazada: reglas en rojo: {cola}. {SUFIJO}")
        fallos = [f"{modulo}.{test}" for test, modulo in re.findall(r"^(?:FAIL|ERROR): (\S+) \(([\w.]+)\)", salida, re.M)]
        error.fallos = fallos if (summary := re.search(r"^FAILED \(([^)]*)\)", salida, re.M)) and len(fallos) >= sum(int(n) for _, n in re.findall(r"(failures|errors)=(\d+)", summary.group(1))) else None
        raise error
    return None
