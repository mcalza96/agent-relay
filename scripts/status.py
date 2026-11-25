#!/usr/bin/env python3
"""Mueve la fila de un ticket en su STATUS por la máquina de estados del flujo.

    status.py marcar <raíz> TICKET ESTADO [--nota "texto"]

`<raíz>` es el repo de la app o la carpeta de gestión (la resuelve `gestion.raiz_gestion`).
Escribe `ESTADO AAAA-MM-DD (nota)` en la celda de estado y la fecha en `Updated`.

Por qué (2026-11-17, épica TEMPORIZADORES de costos): a mano, las filas quedaron en
«descartado» y «done», que ningún lector del flujo conoce (cierre_auto, el tablero).
Aquí solo entran los estados de SKILL.md y references/file-mode.md, y solo por sus flechas.
Una fila que ya está fuera del flujo no se mueve: se corrige a mano una vez.
"""
from __future__ import annotations

import argparse
import datetime
import glob
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cierre_auto  # noqa: E402
import gestion  # noqa: E402
from dw.entrega import _EXCEPCION_RE  # noqa: E402 (un solo regex: no se copia)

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

# La celda State lleva el estado (+ fecha y una referencia corta); la historia
# va al reporte del ticket (TABLERO-EN-CODIGO, dueño M-1579): antes, celdas de
# más de 200 caracteres hacían de bitácora y nadie las leía.
MAX_CELDA = 200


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
    anterior = celdas[3]
    base = " ".join((nota or "").split())
    vistas = {m.group(0) for m in _EXCEPCION_RE.finditer(f"{nuevo} {hoy} {base}")}
    for cita in (m.group(0) for m in _EXCEPCION_RE.finditer(anterior)):
        if cita not in vistas:
            vistas.add(cita)
            base = f"{base} {cita}".strip()
    texto = f"{nuevo} {hoy}" + (f" ({base})" if base else "")
    if len(texto) > MAX_CELDA:
        raise ValueError(f"{ticket}: la celda State quedaría en {len(texto)} caracteres"
                         f" (máximo {MAX_CELDA}); la historia va al reporte del ticket, no a la celda")
    resultado = cierre_auto.escribir_estado(ruta, ticket, texto.replace("|", "\\|"),
                                            vigente=lambda c: estado_de(c) == actual, actualizado=hoy)
    if resultado != "ok":
        raise ValueError(f"{ticket}: no se escribió ({resultado}); otro proceso movió {ruta}, reintenta")
    # GESTION-COMMITEADA: la fila queda commiteada en el acto, por el punto único.
    # `commitear` nunca lanza: si falla deja línea en el log y la fila sigue viva.
    gr = gestion.raiz_gestion(raiz)
    gestion.commitear(gr, [os.path.relpath(os.path.abspath(ruta), gr)],
                      f"gestion: status.py marcar {ticket} {nuevo}")
    return f"{ticket}: {actual} → {nuevo} en {ruta}"


def revisar(gestion_raiz: str) -> list[str]:
    """Filas de los epic-*/STATUS.md con estado fuera del flujo (TABLERO-EN-CODIGO).

    El tablero lo mueve el código: `check` (focus.py) marca estas filas y no se
    mergea encima de un tablero desfasado. Ignora la cabecera y el separador.
    """
    gr = gestion.raiz_gestion(gestion_raiz)
    flags: list[str] = []
    for ruta in sorted(glob.glob(os.path.join(gr, "epic-*", "STATUS.md"))):
        try:
            with open(ruta, encoding="utf-8") as f:
                lineas = f.read().split("\n")
        except OSError:
            continue
        for n, linea in enumerate(lineas, 1):
            celdas = cierre_auto._celdas(linea)
            if not celdas or len(celdas) < 4 or celdas[0] in ("Ticket", ""):
                continue
            if all(re.fullmatch(r"-+", c.strip()) for c in celdas):
                continue
            if estado_de(celdas[3]) is None:
                flags.append(f"{ruta}:{n}: {celdas[0][:40].strip()}: la fila dice"
                             f" «{celdas[3].strip()[:80]}», fuera del flujo"
                             f" (usa uno de: {', '.join(FLUJO)})")
    return flags


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)
    m = sub.add_parser("marcar", help="mueve la fila de TICKET a ESTADO")
    m.add_argument("raiz")
    m.add_argument("ticket")
    m.add_argument("estado")
    m.add_argument("--nota")
    r = sub.add_parser("revisar", help="marca las filas con estado fuera del flujo")
    r.add_argument("raiz")
    args = parser.parse_args(argv)
    if args.cmd == "revisar":
        flags = revisar(args.raiz)
        for flag in flags:
            print(f"FLAG {flag}")
        if not flags:
            print("ok")
        return 1 if flags else 0
    try:
        print(marcar(args.raiz, args.ticket, args.estado, args.nota))
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
