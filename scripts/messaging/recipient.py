"""SEND-DESTINO-VALIDO: validación del destinatario de `inbox.py send`.

Vive aquí, fuera de `inbox.py`, porque ese módulo tiene su deuda R5 congelada:
crecerlo rompe la frontera. `inbox` se importa tarde para no cerrar el ciclo.
"""
from __future__ import annotations

import difflib

import messaging.to_owner as al_dueno
from core.records import sesiones  # CORTE-CAPAS-MAILBOX: capa 0


def registro(root: str) -> dict:
    """`.pm-sessions.json`; si no se puede leer, falla cerrado (no se escribe nada)."""
    try:
        datos = sesiones(root)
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


def nombres_validos(root: str, registros: dict) -> set[str]:
    """Buzones escribibles fuera de `dev-*`: roles y sesiones registradas.

    Sin devs: `validar_cli` resuelve `dev-*` antes, y consultar el puerto por
    cada dev solo para sugerir dejaba colgado minutos un `send` a un destino
    inválido (`check`, 29 min el 2026-11-26 23:2x)."""
    from messaging import store as origen  # perezoso: store importa este módulo
    validos = {origen.PO_POR_DEFECTO, origen.po_buzon(root), origen.tecnica_buzon(root),
               al_dueno.asistente(root)}
    validos.update(pm for pm, e in registros.items() if sesion_de(e))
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
    from messaging import store as origen  # perezoso: store importa este módulo
    return any(destino.startswith(rol + "-")
               for rol in (origen.PO_POR_DEFECTO, origen.po_buzon(root)))


def validar(root: str, to: str) -> None:
    """Un alias tipo `PO-costos` no crea un buzón fantasma; sugiere el rol real."""
    registros = registro(root)
    if alias_de_rol(to, root) and to not in nombres_validos(root, registros):
        raise error(to, nombres_validos(root, registros))


def validar_cli(root: str, to: str) -> None:
    """Chokepoint de la CLI: roles/sesiones/devs vivos; el resto no se escribe."""
    import messaging.mailbox as inbox
    from messaging import store as origen  # perezoso: store importa este módulo
    # Los remitentes de sistema no tienen buzón al que contestar: falla al
    # tiro, antes de abrir el registro o consultar devs (M-4380/M-4384, #520).
    if to in inbox.SISTEMA:
        # La segunda frase conserva el contrato anterior de `error()` para
        # quienes aún la consultan (test_send_destino_valido); la pista nueva
        # va primero y es la que manda.
        raise ValueError(f"{to} es un remitente de sistema y no recibe mensajes; "
                         f"escribe a {origen.po_buzon(root)} (sin sesión registrada ni rol válido)")
    if to.startswith("dev-"):
        if not inbox._dev_buzon_vivo(root, to):
            raise ValueError("dev terminado: usa inbox.py lanzar")
        return
    registros = registro(root)
    if to.startswith("PM-") or to in nombres_validos(root, registros):
        return
    # Sin registro no hay manera de distinguir un buzón propio legítimo de un
    # fantasma: conserva los buzones libres de siempre, menos los alias de rol.
    if not registros and not alias_de_rol(to, root):
        return
    raise error(to, nombres_validos(root, registros))
