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
import ruteo

PREFIJO = "motor_"
CLAVE = "motor"


def encendido(proyecto: str) -> bool:
    """Única respuesta a «¿el motor trabaja en este proyecto?». Sin clave, no."""
    try: return contrato.leer(proyecto).get(CLAVE) is True
    except (OSError, ValueError): return False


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
        if not info.name.startswith(PREFIJO): continue
        if paquete: modulo = importlib.import_module(paquete + info.name)
        else:
            spec = info.module_finder.find_spec(info.name)
            modulo = importlib.util.module_from_spec(spec); spec.loader.exec_module(modulo)
        halladas.append((modulo.ORDEN, info.name, modulo))
    return [m for _o, _n, m in sorted(halladas, key=lambda t: t[:2])]


def _excepcion(root: str, entry: dict, data: dict, regla: str, motivo: str) -> bool:
    """Escribe el motivo nuevo; avisa solo si cambió la regla o el commit."""
    nueva = {"regla": regla, "motivo": motivo, "commit": data.get("commit")}
    if data.get("excepcion") == nueva:
        return False
    previa = data.get("excepcion") or {}; avisa = previa.get("regla") != regla or previa.get("commit") != nueva["commit"]
    transicionar(root, data["id"], None, excepcion=nueva)
    if avisa:
        import inbox, relay
        ruteo.enviar(root, "tecnico", "motor",
                     f"[encargo] {entry.get('ticket') or data['id']}: el motor no pudo aplicar {regla} "
                     f"a {data['id']}: {motivo}. Resuélvelo y corre "
                     f"{relay.cita('dev_worktree', 'integrar', root, data['id'])}",
                     pm=entry.get("pm"), ticket=entry.get("ticket") or data["id"])
    return True


def _espera(root: str, entry: dict, data: dict, regla: str, motivo: str,
            salida: bool = False) -> bool:
    """Deja el motivo en el recibo; avisa una vez si el hecho no tiene salida automática.

    Mismo camino y dedupe que `_excepcion`: `transicionar` reescribe solo cuando
    cambia el hecho (regla, motivo o commit). La espera con salida automática se
    resuelve sola, así que no molesta al PM; la que no, nombra las tres salidas.
    """
    nueva = {"regla": regla, "motivo": motivo, "commit": data.get("commit")}
    if data.get("espera") == nueva:
        return False
    transicionar(root, data["id"], None, espera=nueva)
    data["espera"] = nueva  # la pasada lo cuenta como avance, no como un `continue` callado
    if salida:
        import relay  # perezoso: relay importa el motor
        pid = data["id"]
        ruteo.enviar(root, "tecnico", "motor",
                     f"[encargo] {entry.get('ticket') or pid}: entregado sin PR y sin salida "
                     f"automática en {regla}: {motivo}. Resuélvelo con "
                     f"{relay.cita('dev_worktree', 'registrar-pr', root, '--pedido', pid, '--pr', '<N>', '--sha', '<SHA>')}, "
                     f"{relay.cita('dev_worktree', 'integrar', root, pid)} o "
                     f"{relay.cita('dev_worktree', 'descartar', root, '--pedido', pid, '--motivo', motivo)}",
                     pm=entry.get("pm"), ticket=entry.get("ticket") or pid)
    return True


def _fallo(root: str, entry: dict, data: dict, regla: str, fase: str, exc: Exception) -> bool:
    """El error pasa por `_excepcion`; si eso falla, línea al log y sigue la pasada."""
    motivo = str(exc) if fase == "avanzar" and isinstance(exc, ValueError) else (
        f"{fase}: {'' if isinstance(exc, ValueError) else type(exc).__name__ + ': '}{exc}")
    try: return _excepcion(root, entry, data, regla, motivo)
    except Exception as otro:
        consumidor._linea(consumidor.ruta(root, "motor", "log"), f"falló {regla}: {type(otro).__name__}: {otro}")
        return False


def avanzar(root: str, directorio: str | None = None) -> bool:
    """Una pasada: True si cambió algún recibo. Idempotente."""
    activas = reglas(directorio)
    avance, vistos = False, {}
    for _pid, data, _path in nucleo.recibos(root):
        proyecto = data.get("project")
        if data.get("status") in nucleo.FINAL or not proyecto or data.get("retenido"):
            continue
        entry, nombre, fase = {}, "", "aplica"
        try:
            enc = vistos.setdefault(proyecto, encendido(proyecto))
            try: entry = nucleo._entry(root, data["id"])
            except ValueError: continue
            previa = data.get("excepcion")
            if previa and (data.get("linea_integrada") or previa.get("commit") != data.get("commit")):
                data = transicionar(root, data["id"], None, _quitar=("excepcion",)); avance = True
            if data.get("espera") and data["espera"].get("commit") != data.get("commit"):
                data = transicionar(root, data["id"], None, _quitar=("espera",)); avance = True
            for regla in activas:
                # SIEMPRE reconcilia un hecho ya ocurrido con el motor apagado;
                # las que crean trabajo siguen exigiendo el interruptor.
                if not getattr(regla, "SIEMPRE", False) and not enc: continue
                nombre, fase = regla.__name__.rpartition(".")[2][len(PREFIJO):], "aplica"
                antes = data.get("espera")
                if not regla.aplica(root, entry, data):
                    if data.get("espera") != antes: avance = True
                    continue
                fase = "avanzar"
                regla.avanzar(root, entry, data)
                avance = True
                if data.get("espera"):  # ya ocurrió: no dejes el motivo viejo en el recibo
                    transicionar(root, data["id"], None, _quitar=("espera",))
                break
        except Exception as exc:
            avance = _fallo(root, entry, data, nombre, fase, exc) or avance
    return avance


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print("uso: motor.py <buzon>", file=sys.stderr); return 2
    try:
        import gestion
        root = gestion.buzon(argv[0])
    except ValueError as e:
        print(f"error: {e}", file=sys.stderr); return 2
    consumidor.correr("motor", root, lambda: avanzar(root), relanzar=lambda: despertar(root))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
