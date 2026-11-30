"""La revisión del PM/PO queda escrita en el recibo; solo `devuelve` frena el merge.

`revisar` es el único escritor del veredicto; `exigir` (en `aprobaciones`) aplica
el freno de `devueltas`, que reutiliza `deriva_returned`. `revisar ok` sigue
disparando `merge_si_cumple` pero ya no es requisito (MERGE-SIN-SEGUNDA-REVISION).
`vigente` ata la revisión al commit entregado: una entrega nueva la deja sin
efecto sin borrar nada. MOTOR-REVISAR. Una revisión ok vale para un commit con el
mismo árbol fusionado con main (COLA-REUBICA-REVISION), solo para informar.
"""
from __future__ import annotations

from datetime import datetime, timezone
import json

_VEREDICTOS = ("ok", "devuelve")


def _lanzamiento(root: str, pedido: str) -> dict:
    """Datos del lanzamiento del pedido; vacío si no está en el log."""
    import inbox
    return next((e for e in inbox.launch_records(root) if e.get("id") == pedido), {})


def _autorizado(root: str, pedido: str, por: str | None) -> dict:
    """Solo el PM dueño del pedido o el PO; nunca el dev que entregó."""
    import roles
    buzon = (por or "").strip()
    if not buzon:
        raise ValueError("revisar exige identidad (AGENT_RELAY_BUZON)")
    if not roles.es_pm(buzon, root):
        raise ValueError(f"{buzon} no puede revisar: solo el PM dueño del pedido o el PO; "
                         "nunca el dev que entregó")
    entry = _lanzamiento(root, pedido)
    dueno = entry.get("pm")
    if buzon != roles.po(root) and buzon != dueno:
        raise ValueError(f"{buzon} no es el PM dueño de {pedido} ({dueno}) ni el PO; "
                         "no puede revisar")
    return entry


def vigente(data: dict) -> bool:
    """¿La revisión corresponde al commit entregado que hay en el recibo?"""
    if not isinstance(data, dict):
        return False
    revision, commit = data.get("revision"), data.get("commit")
    return bool(isinstance(revision, dict) and commit
                and revision.get("commit") == commit)


def deriva_returned(recibo: dict, en_main: bool) -> bool:
    """¿La revisión `devuelve` del recibo deriva `returned`?

    `en_main` es el veredicto de ascendencia del recibo: un merge en main es
    posterior a cualquier devolución y la apaga. Si no, exige veredicto
    `devuelve` vigente sobre el commit entregado. MOTOR-RETURNED-DERIVADO.
    """
    if en_main or not isinstance(recibo, dict):
        return False
    revision = recibo.get("revision")
    return (isinstance(revision, dict) and revision.get("veredicto") == "devuelve"
            and vigente(recibo))


def _recibos(root: str, pr: int):
    """(pedido, datos) de los recibos de la PR; `{}` si no se pueden leer."""
    from dw.nucleo import receipt
    from dw.registro import _pedidos_de_pr
    for pedido in _pedidos_de_pr(root, pr):
        try:
            yield pedido, json.loads(receipt(root, pedido).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            yield pedido, {}


def devueltas(root: str, pr: int) -> list[str]:
    """Frenos del PM: `devuelve` vigente sobre el commit entregado."""
    frenos = []
    for pedido, datos in _recibos(root, pr):
        if deriva_returned(datos, False):
            frenos.append(f"el PM devolvió el pedido {pedido}: "
                          f"{datos['revision'].get('motivo', '')}")
    return frenos


def faltantes(root: str, pr: int) -> list[str]:
    """Pedidos sin `ok` vigente: solo informa, `exigir` ya no la llama."""
    from dw import fila_merge
    sin_revision = []
    for pedido, datos in _recibos(root, pr):
        revision = datos.get("revision") or {}
        if (not isinstance(revision, dict) or revision.get("veredicto") != "ok"
                or not (vigente(datos) or (
                    revision.get("commit") and datos.get("commit")
                    and fila_merge.misma_fusion(datos.get("project", ""),
                                                revision["commit"], datos["commit"])))):
            sin_revision.append(pedido)
    return sin_revision


def revisar(root: str, id: str, veredicto: str, motivo: str = "",
            por: str | None = None) -> dict:
    """Escribe `revision` en el recibo; `devuelve` imprime el marcar para el PM.

    `ok` sobre un pedido con PR registrada llama después a `merge_si_cumple`:
    la política de firmas y la revisión se juzgan en el mismo lugar, y da lo
    mismo si el PO firmó antes o después de este comando.
    """
    from dw.nucleo import receipt
    from dw.transicion import transicionar

    if veredicto not in _VEREDICTOS:
        raise ValueError(f"veredicto «{veredicto}» desconocido; usa: {', '.join(_VEREDICTOS)}")
    motivo = (motivo or "").strip()
    if veredicto == "devuelve" and not motivo:
        raise ValueError("revisar devuelve exige --motivo con el porqué")
    entry = _autorizado(root, id, por)
    ruta = receipt(root, id)
    try:
        recibo = json.loads(ruta.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise ValueError(f"{id}: sin entrega registrada; no se puede revisar") from exc
    commit = recibo.get("commit")
    if not commit:
        raise ValueError(f"{id}: el recibo no tiene commit entregado; no se puede revisar")
    buzon = (por or "").strip()
    fecha = datetime.now(timezone.utc).isoformat(timespec="seconds")
    revision = {"veredicto": veredicto, "commit": commit, "por": buzon,
                "motivo": motivo, "fecha": fecha}
    actual = transicionar(root, id, revision=revision)
    ticket = entry.get("ticket") or recibo.get("ticket")
    if veredicto == "devuelve":
        if not ticket:
            raise ValueError(f"{id}: sin ticket; no se puede imprimir el returned")
        import registros
        print(f'status.py marcar {registros.gestion_de(root)} {ticket} returned '
              f'--nota "{motivo}"')
    elif actual.get("pr"):
        from dw import aprobaciones
        aprobaciones.merge_si_cumple(root, int(actual["pr"]))
    return {"id": id, "veredicto": veredicto, "commit": commit, "por": buzon,
            "motivo": motivo, "fecha": fecha, "ticket": ticket,
            "pr": actual.get("pr")}
