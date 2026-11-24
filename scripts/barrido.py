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
import costo_fondo
import harness
import inbox
import pm_sessions
import proyectos
import vigilar
import wake_nucleo


def _gestiones_de(root: str) -> list:
    """Gestiones con cola de gates que este barrido debe mantener viva.

    El padre del buzon (disposicion prod: <gestion>/inbox) mas la gestion de
    cada proyecto con lanzamiento registrado. Best-effort: lo irresoluble se
    salta sin ruido.
    """
    vistas = set()
    try:
        padre = os.path.dirname(os.path.abspath(root))
        if os.path.isdir(os.path.join(padre, ".sesiones")):
            vistas.add(padre)
    except OSError:
        pass
    try:
        for e in inbox.launch_records(root):
            project = (e or {}).get("project")
            if not project:
                continue
            try:
                import gestion
                vistas.add(gestion.raiz_gestion(project))
            except Exception:
                continue
    except Exception:
        pass
    return sorted(vistas)


def _asegurar_gates(root: str) -> list[str]:
    """GATE-COLA disposicion 7: el barrido asegura el worker vivo (un solo dueno).

    Best-effort: si no se puede asegurar, una linea lo dice (los gates quedan
    en espera hasta el proximo barrido).
    """
    import gate_cola
    salidas = []
    for gestion in _gestiones_de(root):
        try:
            estado = gate_cola.asegurar(gestion)
        except Exception as exc:
            salidas.append(f"cola-gates: sin worker en {gestion} ({exc})")
            continue
        if estado == "arrancado":
            salidas.append(f"cola-gates: worker arrancado en {gestion}")
    return salidas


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
    salidas.extend(_asegurar_gates(root))
    return salidas


def barrer_fondo(casa: str | None = None) -> list[str]:
    """Una vuelta del job único: barre todos los proyectos registrados.

    Por proyecto decide barato (lo mismo que `barrer`: solo despierta
    buzones con no-leídos) y anota la vuelta que lo barrió (candado
    «sin barrido en N vueltas»). M-204: registra `hizo` por proyecto en
    `costo-fondo.jsonl` (best-effort, nunca tumba la vuelta). Sin liderazgo de máquina, sale sin
    barrer dos veces (dos jobs cargados a la vez).
    """
    import barrido_lider
    if not barrido_lider.soy_lider_fondo():
        return ["no es líder del fondo, se omite esta vuelta"]
    turno = proyectos.avanzar_turno(casa=casa)
    salidas = []
    registrados = proyectos.lista(casa=casa)
    if not registrados:
        return [f"vuelta {turno}: sin proyectos registrados"]
    for entry in registrados:
        repo = entry.get("repo", "")
        if not repo or not os.path.isdir(os.path.join(repo, ".git")):
            salidas.append(f"{repo or '?'}: sin repo, se salta")
            continue
        t0 = costo_fondo.ahora_ms()
        try:
            hechos = barrer(repo)
        except (Exception, SystemExit) as exc:
            try:
                costo_fondo.anotar("sweep", wake_nucleo.mailbox_root(repo),
                                   t0, "error")
            except (Exception, SystemExit):
                pass
            salidas.append(f"{repo}: error ({exc})")
            continue
        proyectos.marcar(repo, turno=turno, casa=casa)
        try:
            costo_fondo.anotar("sweep", wake_nucleo.mailbox_root(repo),
                               t0, "hizo")
        except (Exception, SystemExit):
            pass
        salidas.append(f"{repo}: " + ("; ".join(hechos) if hechos else "sin novedades"))
    return salidas


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if argv == ["--fondo"]:
        print("\n".join(barrer_fondo()) or "sin proyectos registrados")
        return 0
    if len(argv) != 1:
        print("uso: barrido.py [--fondo | <repo>]", file=sys.stderr)
        return 2
    print("\n".join(barrer(argv[0])) or "sin buzones con mensajes sin leer")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

# Guard del reap incremental. Vive aqui y no en wake.py porque el puerto
# opencode carga su propia instancia de wake.py: las dos comparten este modulo
# (importado por nombre), así que la restricción de lectura llega al
# `find_all_sessions` que usa `h.sesiones()` en producción.
CANDIDATAS_REAP: dict = {}


def avisar_reap_lento(root, duracion_s, umbral_s, buzon=None, send=None):
    """Avisa al PO si la pasada tardo mas del umbral; sino no escribe nada.

    `send(root, "PO", "barrido", texto)` es el unico efecto. Retorna el texto
    del aviso, o None cuando la pasada esta dentro del umbral.
    """
    if duracion_s <= umbral_s:
        return None
    destino = buzon or root
    texto = (f"[bloqueo] reap de {destino} tardo {duracion_s:.0f} s "
             f"(umbral {umbral_s:g} s): la maquina quedo al 100% de CPU. "
             f"Revisa <gestion>/.sesiones/reap.jsonl antes de bajar el intervalo a 60 s.")
    (send or inbox.send)(root, "PO", "barrido", texto)
    return texto
