#!/usr/bin/env python3
"""Barrido periódico del núcleo: despierta buzones y ejecuta vigilancia."""
from __future__ import annotations

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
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
    por_harness: dict[str, list[tuple[str, dict]]] = {}
    for pm, entry in registros.items():
        if not isinstance(entry, dict) or not entry.get("id") or entry.get("creating"):
            continue
        nombre = entry.get("harness", "opencode")
        por_harness.setdefault(nombre, []).append((pm, entry))

    salidas = []
    for nombre, buzones in sorted(por_harness.items()):
        h = harness.cargar(adapters, nombre).crear(root)
        for pm, entry in buzones:
            if not any(m.unread for m in inbox.messages(root, pm)):
                continue
            sid = entry["id"]
            try:
                estado = h.estado(sid)
                if estado.get("estado") == "inactiva":
                    h.enviar(sid, f"Tienes mensajes sin leer en tu buzón {pm}. Revísalos y responde según corresponda.")
                    linea = f"{pm} {sid}: despertar enviado por mensajes sin leer"
                    wake_nucleo.log(root, pm, linea)
                    salidas.append(linea)
            except Exception as exc:
                linea = f"{pm} {sid}: despertar omitido ({exc})"
                wake_nucleo.log(root, pm, linea)
                salidas.append(linea)
        propios = ()
        if nombre == "opencode":
            adapter = harness.cargar(adapters, nombre)
            propios = (
                ("opencode-sweep", lambda: adapter._wake().sweep(repo)),
                ("pty", lambda: adapter.vigilar_pty(repo)),
            )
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
