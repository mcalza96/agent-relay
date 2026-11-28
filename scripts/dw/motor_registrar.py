"""MOTOR-AVANZAR, regla 2: entregado sin PR → abrir y registrar.

Con línea, solo cuando todos sus pedidos vivos están integrados: así el motor no
congela la línea con un pedido en vuelo. Sin línea (por pedido), apenas llega el
recibo `delivered`. `abrir_pr` empuja y crea (o reutiliza) la PR sobre la rama
correspondiente; el registro reutiliza el gate de entrega por árbol, sin suites
nuevas. Push, `gh` o `register_pr` que rechazan son `ValueError`: el motor los
convierte en una sola excepción con su `[encargo]`.
"""
from __future__ import annotations

from . import abrir_pr, nucleo, registro

ORDEN = 20


def _pendientes(root: str, linea: str) -> list[str]:
    """Pedidos vivos de la línea que aún no están integrados."""
    return [pid for pid, data, _ in nucleo.recibos(root)
            if data.get("linea") == linea and data.get("status") not in nucleo.FINAL
            and not data.get("linea_integrada")]


def aplica(root: str, entry: dict, data: dict) -> bool:
    if data.get("status") != "delivered" or data.get("pr"):
        return False
    if not entry.get("linea"):
        return True  # PR por pedido: no hay integración ni tope de línea que esperar
    return bool(data.get("linea_integrada")) and not _pendientes(root, entry["linea"])


def avanzar(root: str, entry: dict, data: dict) -> None:
    linea = entry.get("linea")
    try:
        pr, sha = abrir_pr.asegurar(root, linea or data["id"])
        registro.register_pr(root, data["id"], pr, sha, via_linea=bool(linea))
    except ValueError as exc:
        if linea:
            raise
        # Un atraso limpio NO se reubica: mergear integra la PR atrasada. Solo
        # el conflicto es excepción, y su [encargo] nombra la salida.
        import relay  # perezoso: relay importa el motor
        raise ValueError(
            f"{exc} Si main avanzó con conflicto, reubica el pedido {data['id']} "
            f"en su worktree con `{relay.cita('dev_worktree', 'reubicar', root, '--pedido', data['id'])}`; "
            "si la fusión es limpia, no reubiques") from exc
