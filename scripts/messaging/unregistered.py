"""PROYECTO-SIN-REGISTRO: aviso de gestión con correo viejo sin registrar.

Casa de `sin_registro` (antes en `core.projects`): lee buzones con la primeritiva
de `messaging.mailbox` y el tope de minutos quietos de este paquete; su único llamador,
`messaging.mailbox.check`, la importa de aquí. Solo lectura: no registra nada.
"""
from __future__ import annotations

import datetime
import glob
import os

from messaging import mailbox as inbox  # el mismo módulo que el puente `inbox`
from messaging.store import LINEA_QUIETA_MIN  # espejo de relay-avisos::messaging
import core.projects as proyectos


def sin_registro(root: str, hoy=None, raiz: str | None = None,
                 casa: str | None = None) -> list[str]:
    """Gestiones de la maquina con correo viejo sin leer y sin registrar.

    Descubre por `.sesiones/carga.jsonl`, el dato que el plugin ya escribe en
    cada gestion que toca: no agrega lista nueva. `root` es un buzón
    `<gestion>/inbox` y `raiz` (su directorio padre) es doble para candados.
    Omite registradas y `[[pausado]]`. Solo lee: no registra nada.
    """
    hoy = hoy or datetime.datetime.now().astimezone()
    raiz = raiz or os.path.dirname(os.path.dirname(os.path.abspath(root)))
    registradas = {os.path.realpath(e.get("gestion", "")) for e in proyectos.lista(casa)}
    excluidas = registradas | {os.path.realpath(p) for p in proyectos.pausados(casa)}
    flags = []
    for ruta in sorted(glob.glob(os.path.join(raiz, "*", ".sesiones", "carga.jsonl"))):
        gestion = os.path.dirname(os.path.dirname(ruta))
        if os.path.realpath(gestion) in excluidas:
            continue
        buzon = os.path.join(gestion, "inbox")
        if not os.path.isdir(buzon):
            continue
        viejo = None
        for pm in inbox.mailboxes(buzon):
            for m in inbox.messages(buzon, pm):
                if not m.unread:
                    continue
                horas = inbox.age_hours(m.sent, hoy)
                if horas is not None and horas * 60 > LINEA_QUIETA_MIN:
                    viejo = horas if viejo is None else max(viejo, horas)
        if viejo is None:
            continue
        repo = proyectos.repo_de(gestion, raiz)
        flags.append(
            f"sin registro: {gestion}: correo sin leer hace {viejo:.0f} h; "
            f'[[proyecto]] repo = "{repo}" gestion = "{gestion}"')
    return flags
