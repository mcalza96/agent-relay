"""La revisión del PM/PO queda escrita en el recibo; solo `devuelve` frena el merge.

Bridge (RUST-61): the verdict lives in the `relay` binary
(`request.review`, `request.review_brakes`); this module keeps the same
public API, gathers receipts and launch records, and applies the effects
(writing the receipt, the `devuelve` notice, the merge trigger).
"""
from __future__ import annotations

from datetime import datetime, timezone
import json

from core.records import deriva_returned, vigente  # CORTE-CAPAS-BOARD: capa 0, identidad única


def _lanzamiento(root: str, pedido: str) -> dict:
    """Datos del lanzamiento del pedido; vacío si no está en el log."""
    import messaging.mailbox as inbox
    return next((e for e in inbox.launch_records(root) if e.get("id") == pedido), {})


def _recibos(root: str, pr: int):
    """(pedido, datos) de los recibos de la PR; `{}` si no se pueden leer."""
    from worktree.state import receipt
    from worktree.register import _pedidos_de_pr
    for pedido in _pedidos_de_pr(root, pr):
        try:
            yield pedido, json.loads(receipt(root, pedido).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            yield pedido, {}


def _recibos_json(root: str, pr: int) -> list:
    """Los recibos de la PR como JSON para el binario."""
    return [{"id": pedido, "commit": datos.get("commit"),
             "revision": datos.get("revision") if isinstance(datos.get("revision"), dict) else None}
            for pedido, datos in _recibos(root, pr)]


def devueltas(root: str, pr: int) -> list[str]:
    """Frenos del PM: `devuelve` vigente sobre el commit entregado."""
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.review_brakes", "recibos": _recibos_json(root, pr)})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])
    return list(respuesta.get("frenos") or [])


def revisar(root: str, id: str, veredicto: str, motivo: str = "",
            por: str | None = None) -> dict:
    """Escribe `revision` en el recibo; `devuelve` imprime el marcar para el PM.

    La decisión (veredicto, identidad, recibo) la toma el binario; aquí solo
    se recoge el recibo y el lanzamiento, se proyecta y se disparan los
    efectos de siempre.
    """
    from worktree.state import receipt
    from messaging.store import proyectar_recibo
    import core.roles as roles

    entry = _lanzamiento(root, id)
    try:
        recibo = json.loads(receipt(root, id).read_text(encoding="utf-8"))
        tiene_recibo, commit = True, recibo.get("commit")
    except (OSError, ValueError):
        recibo, tiene_recibo, commit = {}, False, None
    ticket = entry.get("ticket") or recibo.get("ticket")
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.review", "id": id, "veredicto": veredicto,
        "motivo": motivo, "por": por or "", "dueno": entry.get("pm"),
        "po_buzon": roles.po(root), "es_pm": roles.es_pm(por or "", root),
        "tiene_recibo": tiene_recibo, "commit": commit, "ticket": ticket})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])
    revision = dict(respuesta["revision"])
    revision["fecha"] = datetime.now(timezone.utc).isoformat(timespec="seconds")
    actual = proyectar_recibo(root, id, revision=revision)
    if respuesta.get("revision", {}).get("veredicto") == "devuelve":
        import core.records as registros
        print(f'status.py marcar {registros.gestion_de(root)} {respuesta["ticket"]} returned '
              f'--nota "{revision["motivo"]}"')
    elif actual.get("pr"):
        from worktree import approvals as aprobaciones
        aprobaciones.merge_si_cumple(root, int(actual["pr"]))
    return {"id": id, "veredicto": revision["veredicto"], "commit": revision["commit"],
            "por": revision["por"], "motivo": revision["motivo"],
            "fecha": revision["fecha"], "ticket": ticket,
            "pr": actual.get("pr")}
