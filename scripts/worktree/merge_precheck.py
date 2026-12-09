"""MERGE-PRECHECK-FUERA-DE-FILA · lo que un merge puede saber sin suite se revisa antes de encolar.

Primitiva común: `encolar_merge` es el único lugar donde nace un pedido de
merge y llama a `prechequear` antes de `gate_cola.encolar`. Un pedido condenado
no ocupa turno del gate. No escribe, no toma candados, no corre tests: solo
compone validadores que ya existen. Lo que cambie mientras el pedido espera
lo sigue revisando el worker (`_merge_pr`, `_ejecutar_merge`).
"""
from __future__ import annotations

from core import main as refmain
import contextlib
import io
import json


def _motivo(validador, *args) -> str | None:
    """Primera línea del `ValueError` del validador (el texto de siempre), o None."""
    with contextlib.redirect_stdout(io.StringIO()):
        try:
            validador(*args)
        except ValueError as exc:
            return (str(exc).strip().splitlines() or ["rechazado sin detalle"])[0]
    return None


def _falta_preview(root: str, pr: int) -> bool:
    """¿Algún recibo de la PR no tiene preview registrado (ni real ni --sin-preview)?

    Misma llave que el worker (`"preview" not in datos` en `merged_pr` y
    `close`): `--sin-preview` deja la llave vacía y cuenta como registrado.
    Recibos ilegibles no deciden (como en `ui_de_pr`): sin dato no se rechaza.
    """
    from worktree import register as registro
    from worktree.state import receipt
    for pid in registro._pedidos_de_pr(root, pr):
        try:
            datos = json.loads(receipt(root, pid).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if datos.get("pr") != pr:
            continue
        if "preview" not in datos:
            return True
    return False


def prechequear(project: str, root: str, pr: int, head: str | None, *,
                candados_ok: str | None = None, merge_auto: bool = False,
                linea: str | None = None) -> str | None:
    """None si el merge puede encolarse; si no, el motivo del primer chequeo que falla.

    Orden: config, pedido de la PR, PR abierta con ese head (ya mergeada no es
    rechazo: sigue el camino de MERGE-IDEMPOTENTE), firmas, preview (solo
    merge manual con UI, el mismo criterio que exige el worker), conflicto de texto,
    candados y frontera. Si no puede consultar (sin red, head no local), no
    rechaza: lo decide el worker.
    """
    from worktree import approvals as aprobaciones; from worktree import pr_boundary as frontera_pr; from gate import runner as gate; from worktree import merged_pr as pr_mergeada; from worktree import register as registro
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {"op": "worktree.config_valida", "base": root})
    if respuesta.get("motivo") is not None:
        return (respuesta["motivo"].strip().splitlines() or ["rechazado sin detalle"])[0]
    if not registro._pedidos_de_pr(root, pr):
        return f"PR #{pr} sin pedido: la línea o el pedido ya no tiene entregas para mergear"
    try:
        vista = pr_mergeada._vista_pr(project, pr)
    except (ValueError, OSError):
        vista = {}
    if vista.get("state") == "MERGED":
        return None
    actual = vista.get("headRefOid")
    if vista and (vista.get("state") != "OPEN" or head not in (None, actual)):
        return (f"PR #{pr} no está abierta con el head {str(head)[:12]} "
                f"({vista.get('state')}, {str(actual)[:12]}): el head fue modificado")
    if (head := head or actual) is None:  # `mergear` manual sin --head y sin red: lo decide el worker
        return None
    ui = aprobaciones._ui_de_pr(root, pr) is not False
    if (m := aprobaciones._motivo_pendiente(project, root, pr, head, ui)) is not None:
        return m
    if not merge_auto and ui and _falta_preview(root, pr):
        if linea is not None:  # mismo texto que `_mergear_linea` en el worker
            return (f"registra el preview de la línea (registrar-preview --linea {linea}) "
                    "antes del merge")
        return "registra el preview (dev_worktree.py preview) o --sin-preview antes del merge"
    try:
        main = gate.git(project, "rev-parse", refmain.REF)
        gate._commit(project, head)
        al_dia = gate._ancestor(project, main, head)
        if not al_dia:
            limpia, _, archivos = gate._previa_fusion(project, main, head)
            if not limpia:
                return (f"el PR #{pr} atrasa origin/main con conflictos de texto "
                        f"({', '.join(archivos[:5])}): ponla al día y vuelve a registrar")
    except ValueError:
        return None
    if (m := _motivo(gate._candados_borrados, project, head, candados_ok)) is not None:
        return m
    if (m := _motivo(frontera_pr._exigir_frontera, project, main, head, candados_ok)) is not None:
        return m
    return None


def rechazo(entry: dict, root: str, pr: int, head: str, candados_ok: str | None,
            merge_auto: bool, linea: str | None = None) -> dict | None:
    """El resultado `merge-rechazado` (con un aviso por hecho) o None si puede encolarse."""
    motivo = prechequear(entry["project"], root, pr, head,
                         candados_ok=candados_ok, merge_auto=merge_auto, linea=linea)
    if motivo is None:
        return None
    from worktree.approvals import alarma_merge_rojo
    alarma_merge_rojo(root, {"pr": pr, "head": head, "quien": entry.get("pm"),
                             "id": entry.get("ticket"), "merge_auto": merge_auto},
                      "rechazado", motivo)
    return {"estado": "merge-rechazado", "motivo": motivo}
