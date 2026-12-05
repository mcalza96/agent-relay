#!/usr/bin/env python3
"""Puente fino a `relay lanzables` (RUST-52): la única lista vive en Rust.

Toda la decisión (`plan.lanzables` y el resto de ops `plan.*`) la toma el
binario; aquí solo se serializa la entrada, se llama y se deserializa la
salida (patrón `messaging/mailbox.py::_notice`, `gate/queue.py::es_suite_completa`).
Sin lógica de elegibilidad: ningún parseo de STATUS ni de Files, ninguna
condición `espera:`/`hora:` evaluada aquí.

Contrato con el binario (subcomando `lanzables`, nativo en
`crates/relay-cli/src/cmd/lanzables.rs`; todos implementados):
- plan.lanzables {gestion, casa, memo_dir, ahora_min, ahora_epoch, registros_linea, estados} -> {filas}
- plan.sin_cupo {gestion, casa, memo_dir, ahora_min, ahora_epoch, registros_linea, estados} -> {filas}
- plan.oportunidades {filas, root, lineas, entry, gestion} -> {por_ticket, cerrados}
- plan.deps_fila {celdas, ticket} -> {deps}
- plan.dependencias {gestion, ticket} -> {abiertas}
- plan.datos_ticket {gestion, ticket, casa} -> {encontrado, archivos, linea}
- plan.archivos {gestion, ticket, casa} -> {encontrado, archivos}
- plan.linea {gestion, ticket, casa} -> {linea}
- plan.ruta_relativa {gestion, ruta, repo, casa} -> {ruta}
- plan.prompt_dev {gestion, ticket} -> {prompt}
- plan.sesion_pm {root, pm} -> {exigir} (el mensaje lo formatea aquí
  `turn.cita_para`, como antes; el binario solo decide si exigir)
- plan.pm_de_lane {lane, pms} -> {pm}
- plan.entregas_abiertas {root} -> {abiertas: [[id, ruta, recibo, pm, ticket]]}
- plan.diff_linea {linea} -> {archivos}
- plan.diff_pedido {entry, gestion, casa} -> {archivos}
- plan.demanda {gestion, ahora, turno, memo_dir, casa} -> {demanda}

Efectos que se quedan aquí (el binario no bloquea ni escribe): el aviso
durable de hitos (`_avisar_cumplidas`, con el candado del lanzador) y la
escritura del memo de demanda (`escribir_demanda`, best-effort). El `hay`
de la demanda sale de `plan.sin_cupo`, como antes de `_iter_sin_cupo`.
"""
from __future__ import annotations

import datetime
import hashlib
import json
import os
import sys
import tempfile
import time

from core import rust_puente as _puente
from core import receipt_contract
from core.records import (MAX_GLOBAL, REGISTRO_SESIONES,  # noqa: F401 -- reexportados
                          launch_records, pedidos_vivos_por_linea,
                          puede_lanzar)  # (los tests los parchan aquí)

_SUBCOMANDO = "lanzables"


def _respuesta(op: str, carga: dict) -> dict:
    """Una llamada al binario: serializa, llama, deserializa (sin lógica)."""
    carga = dict(carga)
    carga["op"] = op
    return _puente.llamar(_SUBCOMANDO, carga)


def _reloj() -> tuple[int | None, float]:
    """(minutos locales del día, epoch): el `ahora` que el gather necesita.

    Replica `_hora_local` (la fecha es la del día de la pasada): sin reloj no
    hay `hora:` cumplida y la demanda lee el sello como vencido (fail-closed).
    """
    ahora = datetime.datetime.now().astimezone()
    return ahora.hour * 60 + ahora.minute, ahora.timestamp()


def _casa() -> str | None:
    """Registro de la máquina (`AGENT_RELAY_DIR`), si el borde lo conoce."""
    return os.environ.get("AGENT_RELAY_DIR") or None


def _memo_demanda() -> str:
    """El mismo directorio que el barrido: el temp del sistema."""
    return os.path.join(tempfile.gettempdir(), "agent-relay-demanda-memo")


def _base(gestion: str) -> dict:
    """Entradas del gather que el borde resuelve (reloj, memo, registro, clave)."""
    minutos, epoch = _reloj()
    carga: dict = {"gestion": str(gestion), "memo_dir": _memo_demanda(),
                   "registros_linea": sorted(_registros_por_linea(gestion)),
                   "estados": _estados_pedido(gestion)}
    casa = _casa()
    if casa is not None:
        carga["casa"] = casa
    if minutos is not None:
        carga["ahora_min"] = minutos
    carga["ahora_epoch"] = epoch
    return carga


def _repo_de(gestion: str) -> str:
    """Repo registrado para esta gestión, o '' si no aplica."""
    import core.projects as proyectos  # perezoso: el registro lo usa el fondo
    g = os.path.realpath(gestion)
    return next((e["repo"] for e in proyectos.leer().values()
                 if os.path.realpath(e.get("gestion", "")) == g), "")


def _registros_por_linea(gestion: str) -> set[str]:
    """REGISTROS-POR-LINEA: Files que no bloquean choque ni congelamiento.

    La clave la lee el lector único (`receipt_contract`); el binario solo
    recibe la lista ya resuelta en la carga.
    """
    repo = _repo_de(gestion)
    return receipt_contract.registros_por_linea(repo) if repo else set()


def _estados_pedido(gestion: str) -> dict[str, str]:
    """Vida de cada pedido del log, resuelta aquí (`motor.estado_recibo`).

    El binario no ve los dobles de `estado_recibo` ni resuelve el puerto por
    su cuenta: la vida entra como dato, igual que `pedido_abierto` ya
    resuelve sus estados antes de llamar a `cola.pedido_abierto`. Sin puerto
    observable el lector único es fail-closed, como siempre.
    """
    from messaging import store as motor  # perezoso: el motor comparte el lector único
    root = os.path.join(str(gestion), "inbox")
    try:
        registros = launch_records(root)
    except (OSError, ValueError):
        return {}
    estados = {}
    for entry in registros:
        if not isinstance(entry, dict):
            continue
        pid = entry.get("id")
        if not pid:
            continue
        try:
            estados[pid] = motor.estado_recibo(root, entry)
        except Exception:  # noqa: BLE001 -- sin vida legible no se inventa bloqueo
            continue
    return estados


def lanzables(gestion: str, *, avisar: bool = False, lector=None) -> list[dict]:
    """Única lista: la evalúa el binario (`plan.lanzables`); `motivo` None = lanzable.

    `avisar=True` lo pide el lanzador (aviso durable una vez por ticket y
    condición, con el candado del lanzador). `lector` (memo del refresco) no
    cruza el puente: el binario relee lo suyo.
    """
    filas = _respuesta("plan.lanzables", _base(gestion))["filas"]
    if avisar:  # el lanzador: un aviso roto no corta la lista
        for fila in filas:
            try:
                _avisar_cumplidas(os.path.join(str(gestion), "inbox"), fila)
            except Exception as exc:  # noqa: BLE001 -- mismo contrato que antes
                print(f"aviso {fila['ticket']}: {exc}", file=sys.stderr)
    return filas


def lanzables_y_oportunidades_datos(filas: list[tuple[str, str, list[str]]],
                                     root: str | None = None, lineas=(),
                                     *, entry: dict | None = None,
                                     gestion: str | None = None, indice=None,
                                     lector=None):
    """Mapa común de tickets: por_ticket + cerrados (lo decide `plan.oportunidades`).

    `indice`/`lector` no cruzan el puente: el binario reconstruye su memo.
    """
    resp = _respuesta("plan.oportunidades",
                      {"filas": [[e, t, list(c)] for e, t, c in filas],
                       "root": str(root) if root is not None else None,
                       "lineas": list(lineas), "entry": entry,
                       "gestion": str(gestion) if gestion is not None else None})
    por_ticket = {t: [(epic, celdas) for epic, celdas in pares]
                  for t, pares in resp["por_ticket"].items()}
    return por_ticket, set(resp["cerrados"])


_lanzables_y_oportunidades_datos = lanzables_y_oportunidades_datos  # alias interno


def _deps_fila(celdas: list[str], ticket: str) -> list[str]:
    """Dependencias de una fila (`plan.deps_fila`): el campo manda, sin él la prosa."""
    return _respuesta("plan.deps_fila",
                      {"celdas": list(celdas), "ticket": ticket})["deps"]


def dependencias_abiertas(gestion: str, ticket: str) -> list[str]:
    """Dependencias aún abiertas de `ticket` (`plan.dependencias`)."""
    return _respuesta("plan.dependencias",
                      {"gestion": str(gestion), "ticket": ticket})["abiertas"]


def _datos_ticket(gestion: str, ticket: str) -> tuple[bool, set[str], str | None]:
    """(encontrado, Files, `**Línea:**`) en una sola lectura (`plan.datos_ticket`)."""
    resp = _respuesta("plan.datos_ticket",
                      {"gestion": str(gestion), "ticket": ticket, "casa": _casa()})
    return bool(resp["encontrado"]), set(resp["archivos"]), resp["linea"]


def _archivos_ticket(gestion: str, ticket: str) -> tuple[bool, set[str]]:
    """Solo Files (`plan.archivos`), para los llamadores sin línea declarada."""
    resp = _respuesta("plan.archivos",
                      {"gestion": str(gestion), "ticket": ticket, "casa": _casa()})
    return bool(resp["encontrado"]), set(resp["archivos"])


def _linea_ticket(gestion: str, ticket: str) -> str | None:
    """La línea que el ticket declara; None si no la declara (`plan.linea`)."""
    return _respuesta("plan.linea",
                      {"gestion": str(gestion), "ticket": ticket,
                       "casa": _casa()})["linea"]


def _ruta_relativa(gestion: str, ruta: str, repo: str | None = None) -> str:
    """Files y diff a la misma raíz (`plan.ruta_relativa`)."""
    return _respuesta("plan.ruta_relativa",
                      {"gestion": str(gestion), "ruta": str(ruta),
                       "repo": str(repo) if repo is not None else None,
                       "casa": _casa()})["ruta"]


def prompt_dev(gestion: str, ticket: str) -> str | None:
    """Cuerpo de `## Prompt dev` del ticket (`plan.prompt_dev`); None si no sirve."""
    return _respuesta("plan.prompt_dev",
                      {"gestion": str(gestion), "ticket": ticket})["prompt"]


def exigir_sesion_pm(root: str, pm: str, project: str) -> None:
    """Un PM sin sesión registrada se la crea suya (`plan.sesion_pm` decide)."""
    if not _respuesta("plan.sesion_pm",
                      {"root": str(root), "pm": pm})["exigir"]:
        return  # sin registro de sesiones no hay identidad que exigir
    from core import turn  # perezoso: sin importar inbox
    alta = turn.cita_para(project, "wake", "--pm", root, pm, "--repo", project)
    raise ValueError(f"{pm} no tiene sesión registrada en {os.path.join(root, REGISTRO_SESIONES)}. "
                     f"Créala tú, no se le pide al dueño: {alta}")


def _pm_de_lane(lane: str, pms: list[str]) -> str | None:
    """Buzón dueño de la lane (`plan.pm_de_lane`); None sin dueño."""
    return _respuesta("plan.pm_de_lane",
                      {"lane": lane or "", "pms": list(pms)})["pm"]


def _iter_sin_cupo(gestion: str, lector=None):
    """Motivos sin cupo, fila por fila (`plan.sin_cupo`; el memo no cruza)."""
    return iter(_evaluar_sin_cupo(gestion, lector))


def _evaluar_sin_cupo(gestion: str, lector=None) -> list[dict]:
    """La lista completa sin cupo, para quien necesita todas las filas."""
    return _respuesta("plan.sin_cupo", _base(gestion))["filas"]


def _evaluar_con_indice(gestion: str, indice, lector=None):
    """La evaluación sobre el índice ya construido (el binario relee lo suyo)."""
    return iter(_evaluar_sin_cupo(gestion, lector))


def _entregas_abiertas(root: str, lector=None) -> list:
    """(id, ruta, recibo, pm, ticket) de cada recibo no final (`plan.entregas_abiertas`)."""
    return _respuesta("plan.entregas_abiertas",
                      {"root": str(root)})["abiertas"]


def _diff_linea(linea: dict) -> set[str]:
    """Archivos que la rama de la línea cambió contra origin/main (`plan.diff_linea`)."""
    return set(_respuesta("plan.diff_linea", {"linea": dict(linea)})["archivos"])


def _diff_pedido(entry: dict, gestion: str) -> set[str]:
    """Diff del pedido: `base...rama` + `git status` del worktree (`plan.diff_pedido`)."""
    return set(_respuesta("plan.diff_pedido",
                          {"entry": dict(entry),
                           "gestion": str(gestion),
                           "casa": _casa()})["archivos"])


def _ruta_diff_memo(clave: tuple) -> str:
    """Memo en disco por par de shas (ruta local; el binario no lo necesita)."""
    digesto = hashlib.sha256(json.dumps(clave, sort_keys=True).encode()).hexdigest()
    return os.path.join(tempfile.gettempdir(), "agent-relay-diff-memo",
                        digesto[:24] + ".json")


def _avisar_cumplidas(root: str, fila: dict, enviar=None) -> bool:
    """Un [encargo] por ticket y condición: la marca durable evita el doble aviso.

    Efecto del borde (candado del lanzador + marcas + envío): la decisión
    (qué cumplidas, a quién) ya viene en la fila que evaluó el binario.
    """
    cumplidas, avisar = fila.get("cumplidas") or [], fila.get("avisar")
    if not cumplidas or not avisar:
        return False
    import messaging.mailbox as inbox  # perezoso: inbox importa lanzables
    import messaging.routing as ruteo
    from worktree.state import LANZAR_DIR  # único literal del directorio de cola
    enviar = enviar or (lambda r, to, src, txt: ruteo.enviar(r, "resultado", src, txt, pm=to))
    ruta = os.path.join(root, LANZAR_DIR, "hitos-avisados.json")
    with inbox.launch_lock(root):
        try:
            with open(ruta, encoding="utf-8") as f:
                marcas = set(json.load(f))  # dict: la cola glob *.json y espera objetos
        except (OSError, ValueError):
            marcas = set()
        claves = [f"{fila['ticket']}:{c}" for c in cumplidas]
        if all(c in marcas for c in claves):
            return False
        enviar(root, avisar.removeprefix("avisar:"), "lanzador",
               f"[encargo] {fila['ticket']}: hitos cumplidos ({', '.join(cumplidas)})")
        marcas.update(claves)
        inbox.crear_dir_estado(os.path.dirname(ruta))
        with inbox.abrir_estado(ruta + ".tmp", "w", encoding="utf-8") as f:
            json.dump({c: True for c in sorted(marcas)}, f)
        inbox.mover_estado(ruta + ".tmp", ruta)
    return True


def _ruta_demanda_memo(gestion: str) -> str:
    """Ruta del memo de demanda (el binario deriva la misma con sha256)."""
    digesto = hashlib.sha256(os.path.realpath(gestion).encode()).hexdigest()
    return os.path.join(tempfile.gettempdir(), "agent-relay-demanda-memo",
                        digesto[:24] + ".json")


def escribir_demanda(gestion: str, *, turno: int | None = None, ahora=None) -> bool:
    """El barrido anota en cada pasada si la gestión tiene ALGO lanzable.

    Evaluación perezosa: `any` corta en el primer lanzable, sin mirar el
    cupo (el `hay` sale de `plan.sin_cupo`). Best-effort: un fallo al escribir
    no tumba el barrido; el lector es fail-closed si el archivo no está.
    """
    hay = any(f["motivo"] is None for f in _iter_sin_cupo(gestion))
    if turno is None:
        import core.projects as proyectos  # perezoso: el turno del fondo vive en el registro
        turno = proyectos.turno_actual()
    dato = {"gestion": os.path.realpath(gestion), "turno": turno,
            "ts": time.time() if ahora is None else ahora, "demanda": bool(hay)}
    path = _ruta_demanda_memo(gestion)
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        tmp = path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(dato, f, sort_keys=True)
        os.replace(tmp, path)
    except OSError:
        pass
    return bool(hay)


def demanda_de_barrido(gestion: str, *, ahora=None) -> bool:
    """Demanda de otra gestión según el archivo del barrido (`plan.demanda`)."""
    import core.projects as proyectos  # perezoso: el turno del fondo vive en el registro
    return bool(_respuesta("plan.demanda",
                           {"gestion": str(gestion),
                            "ahora": time.time() if ahora is None else ahora,
                            "turno": proyectos.turno_actual(),
                            "memo_dir": _memo_demanda(),
                            "casa": _casa()})["demanda"])
