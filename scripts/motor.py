#!/usr/bin/env python3
"""MOTOR-AVANZAR: un motor bajo `consumidor` avanza el pedido sin esperar a un PM.

`despertar(root)` es el evento (lo llama `transicionar` tras escribir un recibo);
`avanzar(root)` aplica a cada recibo abierto la primera regla que calce. Las
reglas son los módulos `dw/motor_<nombre>.py` (`ORDEN`, `aplica`, `avanzar`):
agregar una regla es agregar un archivo, este módulo no se edita. Sin reloj ni
lanzador de procesos propios: despierta `proyectos.suelto` y corre
`consumidor.correr`. Apagado salvo `motor = true` en `.agent-relay/proyecto.toml`.
"""
from __future__ import annotations

import importlib
import importlib.util
import pkgutil
import sys

import consumidor
import proyectos
from dw import contrato, nucleo
from dw.transicion import transicionar
import roles
import ruteo

PREFIJO = "motor_"
CLAVE = "motor"


def encendido(proyecto: str) -> bool:
    """Única respuesta a «¿el motor trabaja en este proyecto?». Sin clave, no."""
    try:
        return contrato.leer(proyecto).get(CLAVE) is True
    except (OSError, ValueError):
        return False


def despertar(root: str, proyecto: str | None = None) -> None:
    """Evento al motor. Sin proyecto encendido (o sin poder resolverlo), no lanza nada."""
    if proyecto is None:  # el buzón no nombra repo: lo dicen sus recibos abiertos
        proyecto = next((d["project"] for _i, d, _p in nucleo.recibos(root)
                         if d.get("project") and d.get("status") not in nucleo.FINAL
                         and encendido(d["project"])), None)
    if proyecto and encendido(proyecto):
        proyectos.suelto("motor", root)


def reglas(directorio: str | None = None) -> list:
    """Módulos `motor_*` ordenados por `ORDEN`; `directorio` solo para pruebas."""
    if directorio is None:
        import dw
        buscar, paquete = list(dw.__path__), "dw."
    else:
        buscar, paquete = [directorio], ""
    halladas = []
    for info in pkgutil.iter_modules(buscar):
        if not info.name.startswith(PREFIJO):
            continue
        if paquete:
            modulo = importlib.import_module(paquete + info.name)
        else:
            spec = info.module_finder.find_spec(info.name)
            modulo = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(modulo)
        halladas.append((modulo.ORDEN, info.name, modulo))
    return [m for _o, _n, m in sorted(halladas, key=lambda t: t[:2])]


def _excepcion(root: str, entry: dict, data: dict, regla: str, motivo: str) -> bool:
    """Deja `excepcion` en el recibo y avisa UNA vez al PM; igual excepción, ni un aviso más."""
    nueva = {"regla": regla, "motivo": motivo, "commit": data.get("commit")}
    if data.get("excepcion") == nueva:
        return False
    transicionar(root, data["id"], None, excepcion=nueva)
    import inbox
    import relay
    ruteo.enviar(root, "tecnico", "motor",
                 f"[encargo] {entry.get('ticket') or data['id']}: el motor no pudo aplicar {regla} "
                 f"a {data['id']}: {motivo}. Resuélvelo y corre "
                 f"{relay.cita('dev_worktree', 'integrar', root, data['id'])}",
                 pm=entry.get("pm"), ticket=entry.get("ticket") or data["id"])
    return True


def avanzar(root: str, directorio: str | None = None) -> bool:
    """Una pasada: True si cambió algún recibo. Idempotente."""
    activas = reglas(directorio)
    avance, vistos = False, {}
    for _pid, data, _path in nucleo.recibos(root):
        proyecto = data.get("project")
        if data.get("status") in nucleo.FINAL or not proyecto or data.get("retenido"):
            continue
        enc = vistos.setdefault(proyecto, encendido(proyecto))
        try:
            entry = nucleo._entry(root, data["id"])
        except ValueError:
            continue
        previa = data.get("excepcion")
        if previa and (data.get("linea_integrada") or previa.get("commit") != data.get("commit")):
            data = transicionar(root, data["id"], None, _quitar=("excepcion",))
            avance = True
        for regla in activas:
            # Las reglas SIEMPRE reconcilian un hecho ya ocurrido en git, con
            # el motor apagado; las que crean trabajo siguen exigiendo el interruptor.
            if not getattr(regla, "SIEMPRE", False) and not enc:
                continue
            if not regla.aplica(root, entry, data):
                continue
            try:
                regla.avanzar(root, entry, data)
                avance = True
            except ValueError as exc:
                nombre = regla.__name__.rpartition(".")[2][len(PREFIJO):]
                avance = _excepcion(root, entry, data, nombre, str(exc)) or avance
            break
    return avance


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print("uso: motor.py <buzon>", file=sys.stderr)
        return 2
    try:
        import gestion
        root = gestion.buzon(argv[0])
    except ValueError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    consumidor.correr("motor", root, lambda: avanzar(root),
                      relanzar=lambda: despertar(root))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
