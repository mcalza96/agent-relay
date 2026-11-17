#!/usr/bin/env python3
"""Mueve la fila de un ticket en su STATUS por la máquina de estados del flujo.

    status.py marcar <raíz> TICKET ESTADO [--nota "texto"]

`<raíz>` es el repo de la app o la carpeta de gestión (la resuelve `gestion.raiz_gestion`).
Escribe `ESTADO AAAA-MM-DD (nota)` en la celda de estado y la fecha en `Updated`.

Por qué (2026-11-17, épica TEMPORIZADORES de costos): a mano, las filas quedaron en
«descartado» y «done», que ningún lector del flujo conoce (cierre_auto, resumen, el tablero).
Aquí solo entran los estados de SKILL.md y references/file-mode.md, y solo por sus flechas.
Una fila que ya está fuera del flujo no se mueve: se corrige a mano una vez.
"""
from __future__ import annotations

import argparse
import datetime
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cierre_auto  # noqa: E402
import gestion  # noqa: E402

# `dropped` (dueño 2026-11-17, «Sí, agrégalo»): el ticket se abandona sin entrega. Es final como
# closed y exige --nota con el porqué; «superseded» y «descartado» se corrigen a mano a dropped.
FLUJO = {
    "pending": ("in progress", "deferred", "dropped"),
    "in progress": ("reported", "deferred", "dropped"),
    "reported": ("closed", "returned", "dropped"),
    "returned": ("in progress",),
    "deferred": ("pending", "dropped"),
    "closed": (),
    "dropped": (),
}
CON_NOTA = {"dropped"}


def estado_de(celda: str) -> str | None:
    """El estado del flujo con que abre la celda (`closed (auto: …)` → closed), o None."""
    texto = celda.strip().strip("*").strip()
    for estado in sorted(FLUJO, key=len, reverse=True):
        if re.match(re.escape(estado) + r"(?![\w-])", texto):
            return estado
    return None


def marcar(raiz: str, ticket: str, nuevo: str, nota: str | None = None, hoy: str | None = None) -> str:
    if nuevo not in FLUJO:
        raise ValueError(f"«{nuevo}» no es un estado del flujo; usa uno de: {', '.join(FLUJO)}")
    if nuevo in CON_NOTA and not (nota or "").strip():
        raise ValueError(f"{ticket}: {nuevo} exige --nota con el porqué")
    filas = cierre_auto._filas(gestion.raiz_gestion(raiz), ticket)
    if not filas:
        raise ValueError(f"{ticket}: sin fila en los epic-*/STATUS.md")
    if len(filas) > 1:
        raise ValueError(f"{ticket}: fila duplicada en {', '.join(r for r, _, _ in filas)}")
    ruta, _, celdas = filas[0]
    actual = estado_de(celdas[3])
    if actual is None:
        raise ValueError(f"{ticket}: la fila dice «{celdas[3]}», fuera del flujo; corrígela a mano"
                         f" a uno de: {', '.join(FLUJO)}")
    if nuevo not in FLUJO[actual]:
        permitidos = ", ".join(FLUJO[actual]) or "ninguno (es final)"
        raise ValueError(f"{ticket}: {actual} → {nuevo} no está en el flujo; desde {actual}: {permitidos}")
    hoy = hoy or datetime.date.today().isoformat()
    texto = f"{nuevo} {hoy}" + (f" ({' '.join(nota.split())})" if nota else "")
    resultado = cierre_auto.escribir_estado(ruta, ticket, texto.replace("|", "\\|"),
                                            vigente=lambda c: estado_de(c) == actual, actualizado=hoy)
    if resultado != "ok":
        raise ValueError(f"{ticket}: no se escribió ({resultado}); otro proceso movió {ruta}, reintenta")
    return f"{ticket}: {actual} → {nuevo} en {ruta}"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)
    m = sub.add_parser("marcar", help="mueve la fila de TICKET a ESTADO")
    m.add_argument("raiz")
    m.add_argument("ticket")
    m.add_argument("estado")
    m.add_argument("--nota")
    args = parser.parse_args(argv)
    try:
        print(marcar(args.raiz, args.ticket, args.estado, args.nota))
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
