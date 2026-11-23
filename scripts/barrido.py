#!/usr/bin/env python3
"""Barrido periódico del núcleo: despierta buzones y ejecuta vigilancia.

El despertar lo decide el núcleo una sola vez por buzón (`despertar.despertar`):
mismo bucle, candado por buzón, dedup de anunciados y espera ante ocupada. Así
el kick de `inbox send` y esta pasada comparten las líneas `woke` del log y no
envían dos veces. El adapter solo aporta sus pasos propios (reap, pty):
`wake.sweep` no se llama desde aquí porque volvería a despertar. Con
`inbox/.pausa` con dueño, solo se despierta a ese PM y al PO.
"""
from __future__ import annotations

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import despertar
import harness
import inbox
import pm_sessions
import vigilar
import wake_nucleo


def barrer(repo: str) -> list[str]:
    repo = wake_nucleo.repo_arg(repo)
    root = wake_nucleo.mailbox_root(repo)
    adapters = os.path.abspath(os.path.join(os.path.dirname(__file__), "../adapters"))
    registros = pm_sessions.registry(root)
    pausa = inbox.pause(root)
    permitidos = None if pausa is None else (
        {pausa["owner"], "PO"} if pausa["owner"] else {"PO"})

    por_harness: dict[str, list[str]] = {}
    for pm, entry in registros.items():
        if not isinstance(entry, dict) or not entry.get("id") or entry.get("creating"):
            continue
        # El núcleo no nombra ningún harness: solo enruta lo que el registro dice.
        nombre = entry.get("harness")
        if not nombre:
            continue
        por_harness.setdefault(nombre, []).append(pm)

    salidas = []
    for nombre, buzones in sorted(por_harness.items()):
        modulo = harness.cargar(adapters, nombre)
        h = modulo.crear(root)
        for pm in buzones:
            if permitidos is not None and pm not in permitidos:
                continue
            if not any(m.unread for m in inbox.messages(root, pm)):
                continue
            _rc, linea = despertar.despertar(root, pm)
            if linea is not None:
                salidas.append(linea)
        propios = getattr(modulo, "propios_barrido", lambda _repo: ())(repo)
        vigilar.ciclo(h, root, propios=propios)
    return salidas


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) != 1:
        print("uso: barrido.py <repo>", file=sys.stderr)
        return 2
    print("\n".join(barrer(argv[0])) or "sin buzones con mensajes sin leer")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
