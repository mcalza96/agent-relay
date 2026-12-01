"""MOTOR-AVANZAR, regla 2: entregado sin PR → abrir y registrar.

Con línea, solo cuando todos sus pedidos vivos están integrados: así el motor no
congela la línea con un pedido en vuelo. Sin línea (por pedido), apenas llega el
recibo `delivered`. `abrir_pr` empuja y crea (o reutiliza) la PR sobre la rama
correspondiente; el registro reutiliza el gate de entrega por árbol, sin suites
nuevas. Push, `gh` o `register_pr` que rechazan son `ValueError`: el motor los
convierte en una sola excepción con su `[encargo]`.
"""
from __future__ import annotations

import pr_watch

from dw import abrir_pr, lineas, nucleo, registro, transicion
from worktree import batch as _lote

ORDEN = 20


def _pendientes(root: str, linea: str) -> list[str]:
    """Pedidos vivos de la línea que aún no están integrados."""
    return [pid for pid, data, _ in nucleo.recibos(root)
            if data.get("linea") == linea and data.get("status") not in nucleo.FINAL
            and not data.get("linea_integrada")]


def motivo_espera(root: str, entry: dict, data: dict) -> tuple[str, bool] | None:
    """Por qué no se registra hoy; el bool dice si necesita decisión del PM."""
    if data.get("status") != "delivered" or data.get("pr"):
        return None
    linea = entry.get("linea")
    if not linea:
        return None  # PR por pedido: `aplica` siempre da verdadero
    pendientes = [pid for pid in _pendientes(root, linea) if pid != data["id"]]
    if pendientes:
        n = len(pendientes)
        return f"línea {linea} con {n} pedido{'s' if n > 1 else ''} sin integrar", False
    if lineas._pr_de_linea(root, linea) is not None and not lineas._corrige_devuelto(entry):
        return None  # la línea está congelada por su PR: `integrar` reanuda solo
    try:
        ln = nucleo.line(root, linea)
    except ValueError:
        return f"pedido huérfano: línea {linea} sin registro", True
    if ln.get("status") in ("closed", "discarded"):
        return f"línea {linea} cerrada sin PR", True
    if not data.get("linea_integrada"):
        return f"pedido {data['id']} sin integrar en la línea {linea}", False
    return None


def aplica(root: str, entry: dict, data: dict) -> bool:
    if data.get("status") != "delivered":
        return False
    # RE-REGISTRA-REUBICADA: una PR ya registrada cuyo head cambió se registra
    # otra vez. `asegurar` la reencuentra por rama (push fast-forward: reubicar
    # fusiona, sin lease) y `register_pr` acepta el mismo número.
    if (not entry.get("linea") and data.get("pr") and data.get("pr_head")
            and data.get("reubicada") and data.get("commit") != data["pr_head"]
            and not data.get("reubicando")):
        return True
    if data.get("pr"):
        return False
    # RETRY-PR-ABIERTA-REGISTRA: un recibo con rastro de PR propia se registra
    # solo aunque arrastre la línea y la espera del lote (#928). `pr_propia` es
    # el único detector, compartido con `decidir`; sin esto el retry queda
    # atrapado en una espera de lote que nadie resuelve. Solo acota al lote:
    # las líneas normales conservan su regla de pedidos sin integrar.
    if _lote.es_linea_lote(data.get("linea")) and _lote.pr_propia(data):
        return True
    if not entry.get("linea"):
        return True  # PR por pedido: no hay integración ni tope de línea que esperar
    if bool(data.get("linea_integrada")) and not _pendientes(root, entry["linea"]):
        return True
    motivo = motivo_espera(root, entry, data)
    if motivo:
        import motor  # perezoso: motor importa la regla
        motor._espera(root, entry, data, "registrar", motivo[0], salida=motivo[1])
    return False


def _cerrar_superseded(root: str, entry: dict, data: dict, pr_nueva: int) -> None:
    """Cierra la PR de las entregas superseded por este pedido, si sigue abierta."""
    if entry.get("linea"):
        return
    ticket = abrir_pr.ticket_de(root, data["id"], data)
    if not ticket:
        return
    por_id = abrir_pr.tickets_por_id(root)
    fallos = []
    for pid, datos, _ruta in nucleo.recibos(root):
        if (datos.get("status") != "superseded"
                or datos.get("superseded_by") != data["id"]
                or abrir_pr.ticket_de(root, pid, datos, por_id) != ticket):
            continue
        anterior = datos.get("pr") or datos.get("pr_abierta")
        if not anterior or anterior == pr_nueva:
            continue
        project = datos.get("project") or entry["project"]
        if lineas._pr_sigue_abierta(project, anterior) is not True:
            continue
        try:
            pr_watch._gh(project, "pr", "close", str(anterior), "--comment",
                         f"Reemplazada por #{pr_nueva} ({data['id']})")
        except Exception as exc:  # un `gh` que falla no deshace el registro
            fallos.append(f"#{anterior}: {exc}")
    if fallos:
        transicion.transicionar(root, data["id"], None, cierre_pr_fallido=fallos)


def avanzar(root: str, entry: dict, data: dict) -> None:
    linea = entry.get("linea")
    try:
        pr, sha = abrir_pr.asegurar(root, linea or data["id"])
        registro.register_pr(root, data["id"], pr, sha, via_linea=bool(linea))
        _cerrar_superseded(root, entry, data, pr)
    except nucleo.Espera:
        raise  # el motor la guarda como espera; el envoltorio no le borra el tipo
    except ValueError as exc:
        if linea:
            raise
        # Un atraso limpio NO se reubica: mergear integra la PR atrasada. Solo
        # el conflicto es excepción, y su [encargo] nombra la salida.
        from core import turn  # perezoso: sin importar el motor
        raise ValueError(
            f"{exc} Si main avanzó con conflicto, reubica el pedido {data['id']} "
            f"en su worktree con `{turn.cita('dev_worktree', 'reubicar', root, '--pedido', data['id'])}`; "
            "si la fusión es limpia, no reubiques. Tras reubicar, el motor empuja y "
            "re-registra solo: no corras registrar-pr") from exc
