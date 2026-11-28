#!/usr/bin/env python3
"""RUTEO-POR-CLASE: tabla única de clase -> rol destinatario -> modo.

Ningún emisor decide a qué buzón escribe: declara la clase y esta tabla decide.
La documentación de la tabla vive en `references/inbox.md`; la lógica, solo aquí.
"""
from __future__ import annotations

import re

# Una sola fila por clase: (rol, modo). `firma` se resuelve con `aprobaciones.politica`.
TABLA = {
    "firma": ("firma", "buzon-despierta"),
    "autorizacion": ("tecnica", "buzon-despierta"),
    "decision": ("po", "buzon-despierta"),
    "al-dueno": ("al-dueno", "buzon-despierta"),
    "tecnico": ("pm", "buzon-despierta"),
    "resultado": ("pm", "buzon-silencioso"),
    "estado": ("po", "consultable"),
}
CLASES = frozenset(TABLA)
MODOS = frozenset({"buzon-despierta", "buzon-silencioso", "consultable"})
_MARCA = re.compile(r"\{clase:([a-z-]+)\}$")


def validar_clase(clase: str) -> None:
    """Clase fuera de la tabla: ValueError, antes de escribir nada."""
    if clase not in TABLA:
        raise ValueError(f"clase de ruteo desconocida {clase!r}; usa una de {sorted(CLASES)}")


def modo_de(clase: str) -> str:
    validar_clase(clase)
    return TABLA[clase][1]


def _pedido(root: str, ticket: str | None, pr: int | None) -> dict:
    """El recibo del pedido: lo que dice el ticket o lo que registroó la PR."""
    from dw import nucleo
    if ticket:
        for pid, datos, _ruta in nucleo.recibos(root):
            if pid == ticket or datos.get("ticket") == ticket:
                return datos
    if pr is not None:
        from dw.registro import _pedidos_de_pr
        ids = set(_pedidos_de_pr(root, pr))
        for pid, datos, _ruta in nucleo.recibos(root):
            if pid in ids:
                return datos
    return {}


def _buzon_firma(root: str, pedido: dict, pr: int | None) -> list[str]:
    """Buzones de los roles que firman esta PR según la política vigente."""
    project = pedido.get("project")
    if not project:
        return []
    from dw.aprobaciones import _ui_de_pr, politica
    import roles
    ui = _ui_de_pr(root, pr) if pr is not None else None
    firmantes = politica(project, ui=(ui is not False))
    return [b for rol in firmantes
            if (b := roles.buzon_de_rol(rol, root))]


def _destinos(root: str, clase: str, *, ticket: str | None,
              pr: int | None, pm: str | None) -> list[str]:
    """Buzones resolubles para la clase; `pm` es el destino explícito de la línea."""
    if pm:
        return [pm]
    rol = TABLA[clase][0]
    if rol == "al-dueno":
        import al_dueno
        return [al_dueno.asistente(root)]
    if rol == "pm":
        return [b for b in [_pedido(root, ticket, pr).get("pm")] if b]
    pedido = _pedido(root, ticket, pr)
    if rol == "firma":
        return _buzon_firma(root, pedido, pr)
    import roles
    return [b for b in [roles.buzon_de_rol(rol, root)] if b]


def enviar(root: str, clase: str, remitente: str, texto: str, *,
           ticket: str | None = None, pr: int | None = None,
           pm: str | None = None) -> str | None:
    """Única entrada: resuelve destino, marca la clase y envía por `inbox.send`.

    Sin destinatario resoluble no descarta: va al asistente del dueño y el texto
    lo dice. Un hecho que toca dos roles en el mismo buzón escribe una sola fila.
    """
    validar_clase(clase)
    if modo_de(clase) == "consultable":
        # ESTADO-NO-ES-MENSAJE: ni buzón ni despertar; una fila por clave.
        import estado_avisos
        estado_avisos.anotar(root, remitente, texto, ticket=ticket, pr=pr)
        return None
    destinos = _destinos(root, clase, ticket=ticket, pr=pr, pm=pm)
    sin_destino = not destinos
    if sin_destino:
        import al_dueno
        destinos = [al_dueno.asistente(root)]
        texto = re.sub(r"^\[[^\]]+\]", "[al-dueño]", texto or "", count=1)
        if not texto.startswith("[al-dueño]"):
            texto = f"[al-dueño] {texto}"
        texto = f"{texto} (sin destinatario para {clase}; se envía por al-dueno)"
    marcado = f"{texto} {{clase:{clase}}}"
    import inbox
    mid = None
    for buzon in dict.fromkeys(destinos):
        # El aviso de un ruteo sin destino lo firma el emisor de sistema canónico.
        de = "check" if sin_destino else remitente
        enviado = inbox.send(root, buzon, de, marcado)
        mid = mid or enviado
    return mid


def clase_de(texto: str) -> str | None:
    """La marca que `enviar` deja al final; la usa `inbox.send` si también la recibe."""
    m = _MARCA.search(texto or "")
    return m.group(1) if m else None
