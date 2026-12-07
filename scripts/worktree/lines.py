#!/usr/bin/env python3
"""Ramas de integración del PM (abrir, integrar, sincronizar, cerrar)."""
from __future__ import annotations

import json
from core.records import line_requests  # CORTE-CAPAS-BOARD: capa 0
from worktree.state import line

# `line_requests` se reexporta desde core.records (CORTE-CAPAS-BOARD).


def _linea_rust(op: str, **datos) -> dict:
    """`relay request line` (RUST-66 3): un `error` del Rust sale como ValueError."""
    from core import rust_puente
    respuesta = rust_puente.llamar("request line", {"op": op, **datos})
    if "error" in respuesta:
        raise ValueError(respuesta["error"])
    return respuesta


def _borrar_rama_remota(project: str, rama: str) -> str | None:
    """Borra origin/<rama> solo si su tip está en origin/main. RUST-66 3: relay-request::lineas_remotas."""
    return _linea_rust("line.borrar_rama_remota", project=project, rama=rama)["motivo"]


def _registro_activo(root: str, nombre: str) -> bool:
    """¿El registro `.lineas/<nombre>.json` existe y su línea sigue activa? Fail-closed: False.

    RUST-66 3a/2: relay-request::lineas::registro_vivo.
    """
    from core import rust_puente
    return rust_puente.llamar("request line", {"op": "line.registro_activo", "root": str(root),
                                               "nombre": nombre})["activo"]


def _pr_abierta_de_linea(root: str, name: str) -> int | None:
    """PR de la línea: la del recibo más reciente que registró una, o None. RUST-66 3a/2: relay-request::lineas."""
    from core import rust_puente
    return rust_puente.llamar("request line", {"op": "line.pr_abierta", "root": str(root), "nombre": name})["pr"]


def _pr_sigue_abierta(project: str, pr: int) -> bool | None:
    """True si la PR sigue abierta; False si cerró; None si no verificable."""
    import worktree.pr_watch as pr_watch
    try:
        pr_watch.pull_identity(project, pr, require_open=True)
    except ValueError as exc:
        if "ya no está abierto" in str(exc):  # pr_watch.pull_identity: cerrada/mergeada
            return False
        return None
    return True


def _on_line(ln: dict) -> str:
    """Valida rama + directorio del worktree de la línea y devuelve su HEAD. RUST-66 3: lineas_sync."""
    return _linea_rust("line.en_linea", ln=ln)["head"]


def _bloqueo_revert(root: str, entry: dict, ln: dict, archivos: list[str], operacion: str) -> None:
    """Avisa al PM con [bloqueo] qué archivo frenó el revert en su línea."""
    import messaging.routing as ruteo
    culpables = ", ".join(archivos) if archivos else "sin archivos listados"
    ruteo.enviar(root, "tecnico", "dev_worktree",
                 f"[bloqueo] {operacion} de {entry['id']} en {ln['branch']} en conflicto "
                 f"({culpables}): revert abortado, línea intacta. Resuélvelo a mano en "
                 f"{ln['directory']} y repite.", pm=entry["pm"])


def revertir_integra(root: str, entry: dict, motivo: str) -> str | None:
    """Chokepoint LINEA-REVERT: revierte la `Integra` del pedido en su línea.

    Idempotente; sin línea activa o sin integra propia ⇒ None
    (RUST-66 3d: relay-request::lineas_integra::revertir_integra).
    """
    if not entry.get("linea"):
        return None
    hecho = _linea_rust("line.revertir_integra", root=str(root), nombre=entry["linea"], id=entry["id"],
                        ticket=entry.get("ticket") or "", motivo=motivo)
    if hecho.get("conflicto") is not None:
        archivos = hecho["conflicto"]
        ln = line(root, entry["linea"])
        _bloqueo_revert(root, entry, ln, archivos, f"revert de Integra {entry['id']}")
        raise ValueError(f"conflicto al revertir Integra {entry['id']} en {ln['branch']} "
                         f"({', '.join(archivos) if archivos else 'sin archivos listados'}): "
                         "revert abortado, línea intacta, PM avisado con [bloqueo]")
    return hecho["head"]


def sync_line(root: str, name: str, *, abort_on_conflict: bool = False) -> dict:
    """Merge de origin/main en la línea bajo launch_lock. RUST-66 3: relay-request::lineas_sync."""
    return _linea_rust("line.sincronizar", root=str(root), nombre=name, abortar=abort_on_conflict)


def close_line(root: str, name: str, integrated_sha: str, synchronize: bool = False,
               *, pr_head: str | None = None) -> dict:
    """RUST-66 3c: `relay dev_worktree cerrar --linea` is native."""
    from core import rust_puente
    import subprocess
    r = subprocess.run([str(rust_puente._binario()), "dev_worktree", "cerrar", str(root), "--linea", name,
                        "--integrado", integrated_sha, "--completo",
                        *(["--sincronizar"] if synchronize else []),
                        *(["--pr-head", pr_head] if pr_head else [])], capture_output=True, text=True)
    if r.returncode:
        raise ValueError(r.stderr.removeprefix("error: ").split("\nNo retires manualmente")[0].strip())
    return json.loads(r.stdout)


def _descartar_nativo(root: str, nombre: str, motivo: str) -> dict:
    """RUST-66 3b: `relay dev_worktree linea descartar` is native."""
    from core import rust_puente
    import subprocess
    r = subprocess.run([str(rust_puente._binario()), "dev_worktree", "linea", "descartar", str(root),
                        "--linea", nombre, "--motivo", motivo, "--completo"], capture_output=True, text=True)
    if r.returncode:
        raise ValueError(r.stderr.removeprefix("error: ").strip())
    return json.loads(r.stdout)


def retirar_si_huerfana(root: str, entry: dict, resultado: dict) -> dict:
    """LINEA-HUERFANA: retira la línea al quedar sin pedidos vivos ni PR abierta."""
    nombre = entry.get("linea")
    if not nombre:
        return resultado
    import worktree.pr_watch as pr_watch
    abierta = _registro_activo(root, nombre)
    vivos = pr_watch.pedidos_vivos_por_linea(root).get(nombre)
    pr = _pr_abierta_de_linea(root, nombre)
    if (abierta and not vivos
            and (pr is None or _pr_sigue_abierta(entry["project"], pr) is False)):
        _descartar_nativo(root, nombre, "sin pedidos vivos")
    return resultado
