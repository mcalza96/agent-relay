#!/usr/bin/env python3
"""Ramas de integración del PM (abrir, integrar, sincronizar, cerrar)."""
from __future__ import annotations

from pathlib import Path
import json
from worktree import state as nucleo
from core.records import line_requests  # CORTE-CAPAS-BOARD: capa 0
from worktree.state import _entry, _line_path, git, line, receipt
from messaging.store import escribir_estado, proyectar_recibo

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


def _retirar_linea(root: str, ln: dict, estado: dict, *, forzado: bool,
                   head: str | None = None) -> dict:
    """Retiro físico de la línea; asume `launch_lock`. RUST-66 3: relay-request::lineas_retiro."""
    nuevo = _linea_rust("line.retirar", root=str(root), ln=ln, estado=estado, forzado=forzado, head=head)
    ln.clear()
    ln.update(nuevo)
    return ln


def close_line(root: str, name: str, integrated_sha: str, db_path: str, synchronize: bool = False,
               *, pr_head: str | None = None) -> dict:
    """Cierra lo que la PR integró y retira la rama si su punta está en main.

    RUST-66 3c: las comprobaciones y la decisión viven en relay-request::lineas_cierre;
    aquí quedan la vida de los pedidos, la sincronización de main y el cierre de cada
    recibo (worktree.close, paso 2 de MD-4).
    """
    import messaging.mailbox as inbox
    import worktree.pr_watch as pr_watch
    from worktree import close as _cierre  # tardío: rompe el ciclo lineas<->cierre
    if not _line_path(root, name).is_file():
        raise ValueError(f"la línea {name} no existe")
    previo = _linea_rust("line.verificar_integrada", root=str(root), nombre=name,
                         integrado=integrated_sha, pr_head=pr_head)
    sha, head = previo["sha"], previo["head"]
    aviso = _cierre._traer_main_con_aviso(line(root, name)["project"]) if synchronize else None
    vivos = pr_watch.pedidos_vivos_por_linea(root).get(name, []) if previo["pr_head"] else []
    plan = _linea_rust("line.decidir_cierre", root=str(root), nombre=name, sha=sha, head=head,
                       pr_head=previo["pr_head"], vivos=vivos)
    closed = [_cierre.close(root, pid, sha, db_path)["id"] for pid in plan["cerrar"]]
    left, vivos_tras = plan["quedan"], plan["vivos"]
    with inbox.launch_lock(root):
        if plan["sin_retiro"]:
            # Decisión «A»: con vivos o con la punta fuera de main no se retira.
            path = _line_path(root, name)
            actual = json.loads(path.read_text())
            actual.update(cerrados=closed, sin_integrar=left, vivos=vivos_tras)
            escribir_estado(str(path), actual)
            hecho = dict(actual, cerrados=closed, sin_integrar=left, vivos=vivos_tras)
        else:
            hecho = _retirar_linea(root, line(root, name),
                                   {"closed": sha, "cerrados": closed, "sin_integrar": left},
                                   forzado=False, head=head)
    return dict(hecho, **{"sin-sincronizar": aviso}) if aviso else hecho


def discard_line(root: str, name: str, reason: str) -> dict:
    """Retira la línea sin merge: cierra su PR, borra worktree y ramas, libera su nombre.

    Un solo retiro (LINEA-CIERRE-LIMPIO 1 y 5); el tip queda en `sha_final`. RUST-66 3:
    relay-request::lineas_descarte. Aquí quedan la identidad del worktree antes y la
    devolución de recibos después: proyectar_recibo toma el mismo candado.
    """
    from datetime import datetime
    path = _line_path(root, name)
    if (reason or "").strip() and path.is_file():
        ln = json.loads(path.read_text())
        if Path(ln["directory"]).exists():
            _on_line(ln)  # identidad (rama + directorio) y limpieza; la base no se compara
    hecho = _linea_rust("line.descartar", root=str(root), nombre=name, motivo=reason or "",
                        fecha=datetime.now().astimezone().isoformat(timespec="seconds"))
    for pid in hecho["devueltos"]:
        data = json.loads(receipt(root, pid).read_text())
        if data.get("status") == "delivered":
            proyectar_recibo(root, pid, _quitar=("linea_integrada", "pr", "pr_head", "preview"))
    return hecho["linea"]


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
        discard_line(root, nombre, "sin pedidos vivos")
    return resultado
