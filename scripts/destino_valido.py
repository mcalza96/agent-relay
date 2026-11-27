"""SEND-DESTINO-VALIDO: validación del destinatario de `inbox.py send`.

Vive aquí, fuera de `inbox.py`, porque ese módulo tiene su deuda R5 congelada:
crecerlo rompe la frontera. `inbox` se importa tarde para no cerrar el ciclo.
"""
from __future__ import annotations

import difflib

import al_dueno
import pm_sessions
import roles


def registro(root: str) -> dict:
    """`.pm-sessions.json`; si no se puede leer, falla cerrado (no se escribe nada)."""
    try:
        datos = pm_sessions.registry(root)
    except Exception as exc:
        raise ValueError(f"no se puede leer el registro de sesiones: {exc}") from exc
    if not isinstance(datos, dict):
        raise ValueError("el registro de sesiones no es un objeto")
    return datos


def sesion_de(entrada) -> str | None:
    """Id de sesión de una entrada del registro; `creating` no cuenta."""
    if isinstance(entrada, str):
        return entrada or None
    if isinstance(entrada, dict) and not entrada.get("creating"):
        return entrada.get("id") or None
    return None


def nombres_validos(root: str, registros: dict, *, devs: bool = True) -> set[str]:
    """Buzones escribibles: roles, sesiones registradas y devs con pedido vivo.

    `devs=False` omite los devs: cada uno consulta el puerto, y con decenas de
    buzones `dev-*` un `send` a un PM tardaba minutos (2026-11-26 22:3x)."""
    import inbox
    validos = {roles.PO_POR_DEFECTO, roles.po(root), roles.tecnica(root),
               al_dueno.asistente(root)}
    validos.update(pm for pm, e in registros.items() if sesion_de(e))
    if not devs:
        return validos
    for buzon in inbox.mailboxes(root):
        if buzon.startswith("dev-") and inbox._dev_buzon_vivo(root, buzon):
            validos.add(buzon)
    for pedido in inbox.launch_records(root):
        ticket = pedido.get("ticket")
        if ticket and inbox._dev_buzon_vivo(root, f"dev-{ticket}"):
            validos.add(f"dev-{ticket}")
    return validos


def sugerencias(destino: str, validos: set[str]) -> list[str]:
    """Los más parecidos: prefijos primero, luego `difflib.get_close_matches`."""
    nombres = sorted(validos)
    prefijos = [n for n in nombres if n.startswith(destino) or destino.startswith(n)]
    otros = [n for n in nombres if n not in prefijos]
    return (prefijos + difflib.get_close_matches(destino, otros, n=3, cutoff=0.3))[:3]


def error(destino: str, validos: set[str]) -> ValueError:
    sug = sugerencias(destino, validos)
    pista = f"; buzones válidos más parecidos: {', '.join(sug)}" if sug else ""
    return ValueError(f"destino {destino!r} sin sesión registrada ni rol válido{pista}")


def alias_de_rol(destino: str, root: str) -> bool:
    return any(destino.startswith(rol + "-")
               for rol in (roles.PO_POR_DEFECTO, roles.po(root)))


def validar(root: str, to: str) -> None:
    """Un alias tipo `PO-costos` no crea un buzón fantasma; sugiere el rol real."""
    registros = registro(root)
    if alias_de_rol(to, root) and to not in nombres_validos(root, registros):
        raise error(to, nombres_validos(root, registros))


def validar_cli(root: str, to: str) -> None:
    """Chokepoint de la CLI: roles/sesiones/devs vivos; el resto no se escribe."""
    import inbox
    if to.startswith("dev-"):
        if not inbox._dev_buzon_vivo(root, to):
            raise ValueError("dev terminado: usa inbox.py lanzar")
        return
    registros = registro(root)
    if to.startswith("PM-") or to in nombres_validos(root, registros, devs=False):
        return
    # Sin registro no hay manera de distinguir un buzón propio legítimo de un
    # fantasma: conserva los buzones libres de siempre, menos los alias de rol.
    if not registros and not alias_de_rol(to, root):
        return
    raise error(to, nombres_validos(root, registros))  # los devs, solo para sugerir
