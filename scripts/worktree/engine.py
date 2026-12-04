#!/usr/bin/env python3
"""MOTOR-AVANZAR: un motor bajo `consumidor` avanza el pedido sin esperar a un PM.

`despertar(root)` is the event (called by `proyectar_recibo` after projecting a receipt);
`avanzar(root)` aplica a cada recibo abierto la primera regla que calce. Las
reglas son los módulos `dw/motor_<nombre>.py` (`ORDEN`, `aplica`, `avanzar`):
agregar una regla es agregar un archivo, este módulo no se edita. Sin reloj ni
lanzador de procesos propios: despierta `proyectos.suelto` y corre
`consumidor.correr`. Apagado salvo `motor = true` en `.agent-relay/proyecto.toml`.
"""
from __future__ import annotations

import importlib
import importlib.util
import json
import os
import pkgutil
import sys
import time

import core.consumer as consumidor
import core.projects as proyectos
from core.bridge import destino_de
from core import receipt_contract as contrato; from worktree import state as nucleo
from messaging.store import proyectar_recibo
import messaging.routing as ruteo
import core.thresholds as umbrales

PREFIJO = "motor_"
CLAVE = "motor"
ESPACIADO_S = 60
TOPE_TRANSITORIO = 3
REVISION_MERGE_S = 600
_MARCAS_AVISO = ("avisado_ts", "recordado_ts", "escalado_ts")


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
    """Reglas ordenadas por `ORDEN`; `directorio` solo para pruebas."""
    if directorio is None:
        from core.layout import MODULES
        halladas = []
        for viejo, (paquete, nuevo) in MODULES.items():
            if paquete != "worktree" or not nuevo.startswith("engine_"): continue
            modulo = importlib.import_module(destino_de(viejo))
            # El puente aliasa al módulo nuevo: conservar el nombre importable
            # de siempre mantiene igual avisos y claves de excepción.
            modulo.__name__ = viejo
            halladas.append((modulo.ORDEN, nuevo, modulo))
        return [m for _o, _n, m in sorted(halladas, key=lambda t: t[:2])]
    buscar = [directorio]
    halladas = []
    for info in pkgutil.iter_modules(buscar):
        if not info.name.startswith(PREFIJO): continue
        spec = info.module_finder.find_spec(info.name)
        modulo = importlib.util.module_from_spec(spec); spec.loader.exec_module(modulo)
        halladas.append((modulo.ORDEN, info.name, modulo))
    return [m for _o, _n, m in sorted(halladas, key=lambda t: t[:2])]


def _aviso_excepcion(root: str, entry: dict, data: dict, regla: str, motivo: str, **kw) -> str | None:
    """Un solo texto para el aviso inicial y para su recordatorio."""
    from core import turn
    pid, ticket = data["id"], entry.get("ticket") or data["id"]
    return ruteo.enviar(root, "tecnico", "motor",
                        f"[encargo] {ticket}: el motor no pudo aplicar {regla} "
                        f"a {pid}: {motivo}. Resuélvelo y corre "
                        f"{turn.cita('dev_worktree', 'integrar', root, pid)}",
                        pm=entry.get("pm"), ticket=ticket, **kw)


def _es_reintentable(regla: str, motivo: str) -> bool:
    """¿El propio motor reintenta esta causa (reubicar + re-registrar)?"""
    from worktree import register as registro
    return registro.es_reintentable(regla, motivo)


def _excepcion(root: str, entry: dict, data: dict, regla: str, motivo: str) -> bool:
    """Escribe el motivo nuevo; avisa solo si cambió la regla o el commit.

    AVISO-MOTOR-UNA-VEZ: la identidad del aviso es (regla, commit), nunca el
    texto del motivo: reescribir la excepción no despierta al PM otra vez.
    Con excepción vigente y sin `avisado_ts` no se sabe si ya se avisó: se avisa
    (fail-closed). Los motivos reintentables se dejan en el recibo; solo `_seguimiento`
    despierta al PM si la causa sigue igual tras el tope.
    """
    nueva = {"regla": regla, "motivo": motivo, "commit": data.get("commit")}
    if data.get("excepcion") == nueva and "avisado_ts" in data:
        return False
    previa = data.get("excepcion") or {}
    estrena = (previa.get("regla") != regla or previa.get("commit") != nueva["commit"]
               or "avisado_ts" not in data)
    if estrena:
        proyectar_recibo(root, data["id"], None, excepcion=nueva,
                     avisado_ts=time.time(),
                     _quitar=_MARCAS_AVISO[1:])
        if not _es_reintentable(regla, motivo):
            _aviso_excepcion(root, entry, data, regla, motivo,
                             hecho=f"motor:{regla}", objeto=data["id"], head=data.get("commit"))
    else:
        proyectar_recibo(root, data["id"], None, excepcion=nueva)
    return True


def _vence_seguimiento(data: dict, ahora: float, tope: float) -> bool:
    """¿Toca recordar o escalar la excepción vigente? Misma condición que `_seguimiento`."""
    exc = data.get("excepcion") or {}
    if not exc.get("regla") or exc.get("commit") != data.get("commit") or "avisado_ts" not in data:
        return False
    if "recordado_ts" not in data:
        return ahora - data["avisado_ts"] > tope
    return "escalado_ts" not in data and ahora - data["recordado_ts"] > tope


def _releer(root: str, data: dict) -> dict:
    """El recibo tal como quedó en disco (con el motivo recién escrito)."""
    try:
        return json.loads(nucleo.receipt(root, data["id"]).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return data


def _sin_excepcion(root: str, data: dict) -> dict:
    """La causa ya no está: se borra la excepción con sus marcas, sin aviso."""
    return proyectar_recibo(root, data["id"], None, _quitar=("excepcion",) + _MARCAS_AVISO)


def _seguimiento(root: str, entry: dict, data: dict, ahora: float, tope: float) -> bool:
    """Un recordatorio y, tras otro tope, un escalamiento al PO; nunca se repiten."""
    exc = data.get("excepcion") or {}
    if not exc.get("regla") or exc.get("commit") != data.get("commit") or "avisado_ts" not in data:
        return False
    if "recordado_ts" not in data and ahora - data["avisado_ts"] > tope:
        proyectar_recibo(root, data["id"], None, recordado_ts=ahora)
        motivo = exc.get("motivo", "")
        if _es_reintentable(exc["regla"], motivo):  # antes del tope solo estaba en el recibo
            motivo = f"sigue igual tras el tope: {motivo}"
        _aviso_excepcion(root, entry, data, exc["regla"], motivo,
                         hecho=f"motor:{exc['regla']}", objeto=data["id"],
                         head=data.get("commit"))
        return True
    if ("recordado_ts" in data and "escalado_ts" not in data
            and ahora - data["recordado_ts"] > tope):
        proyectar_recibo(root, data["id"], None, escalado_ts=ahora)
        pid, head = data["id"], exc["commit"]
        ruteo.enviar(root, "decision", "motor",
                     f"[encargo] {entry.get('ticket') or pid}: {pid} sin acción del PM tras "
                     f"recordatorio ({exc['regla']}, commit {head}): {exc.get('motivo', '')}",
                     objeto=pid, head=head)
        return True
    return False


def _viva(root: str, numero) -> bool:
    """¿Sigue viva la PR bloqueante? Recibo `delivered` con ese `pr`, sin `gh`."""
    return any(dato.get("pr") == numero and dato.get("status") == "delivered"
               for _pid, dato, _ruta in nucleo.recibos(root))


def _aplazar(root: str, entry: dict, data: dict, regla: str, exc, ahora: float) -> bool:
    """Guarda la espera en el recibo; solo `_excepcion` avisa, al agotar el tope."""
    previa = data.get("espera") or {}
    repetida = (previa.get("tipo") == exc.tipo and previa.get("de") == exc.de
                and previa.get("commit") == data.get("commit"))
    desde = previa.get("desde", ahora) if repetida else ahora
    intentos = int(previa.get("intentos", 0)) + 1 if repetida else 1
    if exc.tipo == "transitorio":
        if intentos > TOPE_TRANSITORIO:
            proyectar_recibo(root, data["id"], None, _quitar=("espera",))
            cuando = time.strftime("%H:%M", time.localtime(desde))
            return _excepcion(root, entry, data, regla,
                              f"fallo transitorio tras {intentos} intentos desde {cuando}: {exc}")
        proximo = ahora + ESPACIADO_S * 2 ** (intentos - 1)
    else:
        proximo = ahora + REVISION_MERGE_S
    espera = {"regla": regla, "motivo": str(exc), "commit": data.get("commit"),
              "tipo": exc.tipo, "de": exc.de, "desde": desde,
              "intentos": intentos, "proximo": proximo}
    proyectar_recibo(root, data["id"], None, espera=espera)
    data["espera"] = espera
    if exc.tipo == "merge" and not repetida:
        ticket = entry.get("ticket") or data["id"]
        ruteo.enviar(root, "estado", "motor",
                     f"{ticket} espera el merge de la PR #{exc.de} (solapan archivos); "
                     "el motor re-registra solo al entrar",
                     ticket=ticket, objeto=data["id"])
    return True


def _espera(root: str, entry: dict, data: dict, regla: str, motivo: str,
            salida: bool = False) -> bool:
    """Deja el motivo en el recibo; avisa una vez si el hecho no tiene salida automática.

    Mismo camino y dedupe que `_excepcion`: `proyectar_recibo` reescribe solo cuando
    cambia el hecho (regla, motivo o commit). La espera con salida automática se
    resuelve sola, así que no molesta al PM; la que no, nombra las tres salidas.
    """
    nueva = {"regla": regla, "motivo": motivo, "commit": data.get("commit")}
    if data.get("espera") == nueva:
        return False
    proyectar_recibo(root, data["id"], None, espera=nueva)
    data["espera"] = nueva  # la pasada lo cuenta como avance, no como un `continue` callado
    if salida:
        from core import turn  # perezoso: sin importar el motor
        pid = data["id"]
        ruteo.enviar(root, "tecnico", "motor",
                     f"[encargo] {entry.get('ticket') or pid}: entregado sin PR y sin salida "
                     f"automática en {regla}: {motivo}. Resuélvelo con "
                     f"{turn.cita('dev_worktree', 'registrar-pr', root, '--pedido', pid, '--pr', '<N>', '--sha', '<SHA>')}, "
                     f"{turn.cita('dev_worktree', 'integrar', root, pid)} o "
                     f"{turn.cita('dev_worktree', 'descartar', root, '--pedido', pid, '--motivo', motivo)}",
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
    # M-2371: quien arma el entry resuelve las dependencias abiertas del ticket.
    # worktree → board baja de capa (sin fila nueva en capas.txt); la regla
    # resume solo consume el resultado, ya puesto en el entry.
    from board.launchable import dependencias_abiertas
    gestion = os.path.dirname(os.path.abspath(root))
    avance, vistos, ahora = False, {}, time.time()
    for _pid, data, _path in nucleo.recibos(root):
        proyecto = data.get("project")
        if data.get("status") in nucleo.FINAL or not proyecto or data.get("retenido"):
            continue
        entry, nombre, fase = {}, "", "aplica"
        try:
            enc = vistos.setdefault(proyecto, encendido(proyecto))
            try: entry = nucleo._entry(root, data["id"])
            except ValueError: continue
            ticket = entry.get("ticket") or data.get("ticket") or data["id"]
            entry["de"] = dependencias_abiertas(gestion, ticket)
            previa = data.get("excepcion")
            if previa and (data.get("linea_integrada") or previa.get("commit") != data.get("commit")):
                data = proyectar_recibo(root, data["id"], None,
                                    _quitar=("excepcion",) + _MARCAS_AVISO); avance = True
            if data.get("espera") and data["espera"].get("commit") != data.get("commit"):
                data = proyectar_recibo(root, data["id"], None, _quitar=("espera",)); avance = True
            vigente = data.get("excepcion") or {}
            pendiente_pm = (vigente.get("regla") is not None
                            and vigente.get("commit") == data.get("commit"))
            tope = umbrales.leer(proyecto).get("gate_tope_s", 900)
            # AVISO-ESTADO-ACTUAL: antes de recordar o escalar se reintenta la
            # pasada. Si la causa desapareció, la excepción se borra sin aviso;
            # si sigue, el recordatorio lleva el motivo de ahora, no el guardado.
            reintento = pendiente_pm and _vence_seguimiento(data, ahora, tope)
            if reintento:
                pendiente_pm = False
            for regla in activas:
                # SIEMPRE reconcilia un hecho ya ocurrido con el motor apagado;
                # las que crean trabajo siguen exigiendo el interruptor.
                if not getattr(regla, "SIEMPRE", False) and not enc: continue
                nombre, fase = regla.__name__.rpartition(".")[2][len(PREFIJO):], "aplica"
                espera = data.get("espera") or {}
                if (espera.get("regla") == nombre and espera.get("tipo")
                        and espera.get("commit") == data.get("commit")
                        and ahora < espera.get("proximo", 0)
                        and (espera["tipo"] != "merge" or _viva(root, espera.get("de")))):
                    continue  # (a) espera tomada por el motor, sin vencer
                if pendiente_pm and nombre != "reconciliar":
                    continue  # (b) pedido en manos del PM, con el mismo commit
                antes = data.get("espera")
                if not regla.aplica(root, entry, data):
                    if data.get("espera") != antes: avance = True
                    continue
                fase = "avanzar"
                regla.avanzar(root, entry, data)
                avance = True
                if data.get("espera"):  # ya ocurrió: no dejes el motivo viejo en el recibo
                    proyectar_recibo(root, data["id"], None, _quitar=("espera",))
                if reintento:  # la regla pasó: la excepción vieja ya no es verdad
                    _sin_excepcion(root, data)
                break
            else:
                if reintento:  # ninguna regla calza: no queda nada que pedirle al PM
                    _sin_excepcion(root, data); avance = True
        except nucleo.Espera as exc:
            if reintento:  # el motor volvió a tomar el pedido: la excepción caducó
                data = _sin_excepcion(root, data)
            avance = _aplazar(root, entry, data, nombre, exc, ahora) or avance
        except Exception as exc:
            avance = _fallo(root, entry, data, nombre, fase, exc) or avance
            if reintento:  # sigue fallando: recuerda o escala con el motivo recién visto
                avance = _seguimiento(root, entry, _releer(root, data), ahora, tope) or avance
    return avance


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print("uso: motor.py <buzon>", file=sys.stderr); return 2
    try:
        import core.config as gestion
        root = gestion.buzon(argv[0])
    except ValueError as e:
        print(f"error: {e}", file=sys.stderr); return 2
    consumidor.correr("motor", root, lambda: avanzar(root), relanzar=lambda: despertar(root))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
