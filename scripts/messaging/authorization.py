#!/usr/bin/env python3
"""AUTORIZACION-TIPADA: `--pide <tipo>` lleva la autorización a quien puede darla.

El emisor solo nombra el tipo. El destino lo resuelve aquí, nunca en `inbox.py`
(que solo gana el parser) ni en los adapters. Si ningún rol con buzón tiene
`autoriza:<tipo>`, el mensaje va por `al-dueno`: fail-closed, nunca se da por
authorizado. El núcleo no nombra harness.
"""
from __future__ import annotations

import os
import re
import sys

import messaging.mailbox as inbox
import core.roles as roles
import messaging.routing as ruteo

# Una sola lista: los tipos salen de `roles.ACCIONES`, no de una literal propia.
TIPOS = tuple(sorted(a.split(":", 1)[1] for a in roles.ACCIONES
                     if a.startswith("autoriza:")))

_MARCA = re.compile(
    r"\bautorizacion tipo=(?P<tipo>\S+) ticket=(?P<ticket>\S+) "
    r"head=(?P<head>\S+) PM=(?P<pm>\S+) motivo=", re.IGNORECASE)
_CITA = re.compile(r"\bM-\d+\b")
# `tope` nunca autoriza subir un tope congelado; sí mover lógica o agregar Files.
_TOPE_PROHIBIDO = re.compile(
    r"frontera\.txt|subir\s+(?:el\s+)?tope|elevar\s+(?:el\s+)?tope|"
    r"aumentar\s+(?:el\s+)?tope|tope\s+de\s+frontera", re.IGNORECASE)
_GUIA_TOPE = ("pide mover la lógica a un módulo nuevo o agregar el archivo "
              "nuevo a Files; no se sube el tope de frontera.txt")


def parse(texto: str) -> dict | None:
    """La marca fija (tipo, ticket, head, PM, motivo) de un pedido."""
    encontrada = _MARCA.search(texto or "")
    return dict(encontrada.groupdict()) if encontrada else None


def _mensajes(root: str) -> list[tuple[str, object]]:
    return [(buzon, mensaje) for buzon in inbox.mailboxes(root)
            for mensaje in inbox.messages(root, buzon)]


def _solicitudes(root: str) -> tuple[list, list]:
    todas = _mensajes(root)
    return todas, [(buzon, mensaje, meta) for buzon, mensaje in todas
                   if (meta := parse(mensaje.text))]


def _respondida(root: str, todas: list, mid: str, tipo: str,
                base: str | os.PathLike | None, en: str) -> bool:
    """¿Un buzón con `autoriza:<tipo>` respondió citando el `M-NNN`?

    El `M-NNN` se repite entre buzones: la propia solicitud se excluye por
    buzón + id, no por id suelto (si no, la respuesta en otro buzón se cuenta
    como la solicitud y el pedido nunca cierra).
    """
    autorizados = set(roles.roles_con_autoriza(f"autoriza:{tipo}", base or root))
    return any(not (buzon == en and mensaje.id == mid)
               and mensaje.sender in autorizados
               and mid in _CITA.findall(mensaje.text or "")
               for buzon, mensaje in todas)


def _rutas(motivo: str) -> list[str]:
    """Rutas completas, una por línea: la validación es antes de colapsar el texto."""
    return [linea.strip() for linea in (motivo or "").splitlines()
            if linea.strip().startswith("/") and len(linea.strip()) > 1]


def destino(root: str, tipo: str, *, reemplazos=(),
            base: str | os.PathLike | None = None) -> str | None:
    """Buzón que tiene `autoriza:<tipo>`, o None (fail-closed → al-dueño)."""
    if tipo == "candados-ok" and not reemplazos:
        return None
    buzones = roles.roles_con_autoriza(f"autoriza:{tipo}", base or root)
    return buzones[0] if buzones else None


def pedir(root: str, tipo: str, ticket: str | None, motivo: str,
          sender: str, head: str | None = None, reemplazos=()) -> str | None:
    """Valida, resuelve el destino y envía una autorización por `ruteo.enviar`."""
    if tipo not in TIPOS:
        raise ValueError(f"--pide {tipo!r} desconocido; usa uno de {', '.join(TIPOS)}")
    if not (ticket or "").strip():
        raise ValueError(f"--pide {tipo} necesita --ticket <ID>")
    if not (motivo or "").strip():
        raise ValueError(f"--pide {tipo} necesita el motivo")
    if tipo == "files" and not _rutas(motivo):
        raise ValueError("--pide files exige las rutas completas en el motivo, una por línea")
    if tipo == "tope" and _TOPE_PROHIBIDO.search(motivo):
        raise ValueError("--pide tope no autoriza subir el tope de frontera.txt; "
                         "pide mover lógica a un módulo nuevo o agregar el archivo a Files")
    colapsado = " ".join((motivo or "").split())
    if tipo == "files":
        colapsado = f"{colapsado} · rutas: {'; '.join(_rutas(motivo))}"
    fija = (f"autorizacion tipo={tipo} ticket={ticket} head={head or '-'} "
            f"PM={sender} motivo={colapsado}")
    dest = destino(root, tipo, reemplazos=reemplazos)
    if dest is None:
        texto = f"[al-dueño] {fija}"
        if tipo == "candados-ok" and not reemplazos:
            texto += " (sin reemplazo por assert borrado)"
        if tipo == "tope":
            texto += f" ({_GUIA_TOPE})"
        return ruteo.enviar(root, "al-dueno", sender, texto, ticket=ticket)
    return ruteo.enviar(root, "autorizacion", sender, f"[encargo] {fija}",
                        ticket=ticket, pm=dest)


def pendientes(root: str, tipo: str | None = None,
               base: str | os.PathLike | None = None, corte=None) -> list:
    """Pedidos aún sin responder, con el buzón y la marca fija de cada uno."""
    todas, solicitudes = _solicitudes(root)
    salida = []
    for buzon, mensaje, meta in solicitudes:
        if tipo and meta["tipo"] != tipo:
            continue
        if corte is not None and not inbox._desde_corte(mensaje, corte):
            continue
        if _respondida(root, todas, mensaje.id, meta["tipo"], base, buzon):
            continue
        salida.append((buzon, mensaje, meta))
    return salida


def cita(root: str, tipo: str, ticket: str | None, motivo: str,
         base: str | os.PathLike | None = None) -> tuple[str, str]:
    """Estado de un `M-NNN` citado; la regla está en `roles` (punto de permisos)."""
    return roles.autorizacion_citada(root, tipo, ticket, motivo, base)


def main(argv) -> int:
    """Solo inspección: `python3 autorizacion.py <inbox> [tipo]` lista pendientes."""
    raiz = argv[0] if len(argv) > 0 else ""
    filtro = argv[1] if len(argv) > 1 else None
    for buzon, mensaje, meta in pendientes(raiz, tipo=filtro):
        print(f"{mensaje.id} {buzon} {meta['tipo']} {meta['ticket']} {meta['head']}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
