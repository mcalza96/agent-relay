#!/usr/bin/env python3
"""Elegibilidad de tickets: la UNICA lista `lanzables(gestion)` (CUPO-OCIOSO R2/R4).

Por cada fila `open`/`pending` del tablero devuelve `{ticket, pm, files, motivo}`;
`motivo` None = lanzable ya. Bloquean, en este orden: marca «NO lanzar», PM
ocupado/sin cupo, dependencia abierta, congelamiento, solape con trabajo en
curso o PR abierta, y sin archivos declarados. La consumen el aviso de `check`,
el cupo ocioso y el lanzador (F2): no hay otra funcion ni otra lista.

`inbox.py` importa lo que necesita de aqui. Los insumos que siguen en `inbox.py`
(parseo de STATUS, buzones y registros de lanzamiento) se traen con import
perezoso, el mismo patron que `_filas_status` usa con `cierre_auto`.
"""
from __future__ import annotations

import glob
import json
import os
import re

import pm_sessions
from dw.congela import _congelado

# Dependencias y elegibilidad (antes en inbox.py; viven con la funcion unica).
DEP_RE = re.compile(r"\b[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+\b")  # IDs en Depends on
DEP_CAMPO_RE = re.compile(r"\bdepende\s*:\s*(.+)", re.IGNORECASE)  # `depende: T1, T2`
NO_LANZAR_RE = re.compile(r"\b(?:no|sin)\s+lanzar\b|\bno\s+se\s+lanza\b", re.IGNORECASE)
CUPO_TOPE_DEV = 10  # MAX_GLOBAL del lanzador; el núcleo no importa adapters
ENTREGA_TERMINAL = ("closed", "superseded", "descartado", "finished", "verified")


def _archivos_ticket(gestion: str, ticket: str) -> tuple[bool, set[str]]:
    """(encontrado, rutas en backticks de la seccion Files del ticket).

    Sin archivos declarados = conjunto vacio (no se adivina). NO se infiere nada
    de la prosa: solo backticks con `/` dentro de `## Files`.
    """
    rutas = sorted(glob.glob(os.path.join(gestion, "epic-*", "tickets", ticket + ".md")))
    if not rutas:
        return False, set()
    try:
        with open(rutas[0], encoding="utf-8") as f:
            texto = f.read()
    except OSError:
        return False, set()
    dentro, archivos = False, set()
    for linea in texto.splitlines():
        if re.match(r"##\s+Files\b", linea):
            dentro = True
            continue
        if dentro and re.match(r"##\s+", linea):
            break
        if dentro:
            for m in re.findall(r"`([^`]+)`", linea):
                if "/" in m:
                    archivos.add(m.strip())
    return True, archivos


def _lanzables_y_oportunidades_datos(filas: list[tuple[str, str, list[str]]]):
    """Mapa comun de tickets: por_ticket + cerrados (todas sus filas closed)."""
    from inbox import _empieza, _estado  # perezoso: inbox importa lanzables
    por_ticket: dict[str, list] = {}
    for epic, ticket, celdas in filas:
        por_ticket.setdefault(ticket, []).append((epic, celdas))
    cerrados = {t for t, cs in por_ticket.items()
                if all(_empieza(_estado(c), "closed") for _, c in cs)}
    return por_ticket, cerrados


def _deps_fila(celdas: list[str], ticket: str) -> list[str]:
    """Dependencias de una fila: campo `depende: T1, T2` en Depends on.

    El campo explicito gana; sin el, queda el parseo historico de la prosa
    (`DEP_RE`) para no romper las filas que aun no se migran. Una dependencia
    esta abierta mientras su fila no este `closed` (lo decide quien llama).
    """
    texto = celdas[2] if len(celdas) > 2 else ""
    m = DEP_CAMPO_RE.search(texto)
    if not m:
        return sorted({d for d in DEP_RE.findall(texto) if d != ticket})
    deps = []
    for parte in re.split(r"[,;]", m.group(1)):
        tok = re.match(r"\s*([A-Z][A-Z0-9]*(?:-[A-Z0-9]+)*)\b", parte)
        if tok and tok.group(1) != ticket:
            deps.append(tok.group(1))
    return sorted(set(deps))


def _activos_por_pm(root: str) -> tuple[int, set[str]]:
    """(devs en vuelo, PMs ocupados) desde los registros de lanzamiento.

    Sin leer la base de opencode: cuenta sesiones no procesadas por el reap y
    con recibo no terminal, mas pedidos en cola/reclamados aun no registrados.
    """
    from inbox import devs_procesados, launch_records  # perezoso: inbox importa lanzables
    procesados = devs_procesados(root)
    registros = launch_records(root)
    ids = {e.get("id") for e in registros}
    activos, ocupados = 0, set()

    def vivo(e: dict) -> bool:
        sid = e.get("session")
        if not sid or sid in procesados or e.get("status") in ENTREGA_TERMINAL:
            return False
        pid = e.get("id")
        if pid:
            try:
                with open(os.path.join(root, ".lanzar", pid + ".delivery"), encoding="utf-8") as f:
                    if json.load(f).get("status") in ENTREGA_TERMINAL:
                        return False
            except (OSError, ValueError):
                pass
        return True

    for e in registros:
        if vivo(e):
            activos += 1
            if e.get("pm"):
                ocupados.add(e["pm"])
    for patron in ("*.json", "*.json.claim"):
        for path in glob.glob(os.path.join(root, ".lanzar", patron)):
            pid = os.path.basename(path)
            for sufijo in (".json.claim", ".json"):
                if pid.endswith(sufijo):
                    pid = pid[:-len(sufijo)]
                    break
            if pid in ids:
                continue
            activos += 1
            try:
                with open(path, encoding="utf-8") as f:
                    pm = json.load(f).get("pm")
                if pm:
                    ocupados.add(pm)
            except (OSError, ValueError):
                pass
    return activos, ocupados


def lanzables(gestion: str) -> list[dict]:
    """Unica lista de elegibilidad: `[{ticket, pm, files, motivo}]` por pendiente.

    `motivo` None = lanzable ya; si no, la razon con el estado ACTUAL: marca
    «NO lanzar», PM ocupado/sin cupo, dependencia abierta, congelamiento,
    solape de Files con trabajo en curso o PR abierta, o sin archivos
    declarados. La consumen el aviso de `check` y el lanzador (F2): no hay
    otra funcion ni otra lista (single point of edit).
    """
    from inbox import _empieza, _estado, _filas_status, mailboxes  # perezoso: inbox importa lanzables
    root = os.path.join(gestion, "inbox")
    filas = _filas_status(gestion)
    por_ticket, cerrados = _lanzables_y_oportunidades_datos(filas)
    pms = sorted(p for p in set(mailboxes(root)) | set(pm_sessions.registry(root))
                 if pm_sessions.managed(p))
    activos, ocupados = _activos_por_pm(root)

    curso: dict[str, set[str]] = {}
    for t, cs in por_ticket.items():
        if any(_empieza(_estado(c), "in progress") for _, c in cs):
            for archivo in _archivos_ticket(gestion, t)[1]:
                curso.setdefault(archivo, set()).add(t)
    abiertas = _entregas_abiertas(root)
    archivos_pr = _archivos_pr_por_pm(gestion, abiertas)

    resultado = []
    for t in sorted(t for t, cs in por_ticket.items()
                    if any(_empieza(_estado(c), "open", "pending") for _, c in cs)):
        celdas = next(c for _, c in por_ticket[t]
                      if _empieza(_estado(c), "open", "pending"))
        _, archivos = _archivos_ticket(gestion, t)
        pm = _pm_de_lane(celdas[1] if len(celdas) > 1 else "", pms)
        motivo = None
        if NO_LANZAR_RE.search(" ".join(celdas)):
            motivo = "marca «NO lanzar»"
        elif pm is None:
            motivo = "sin PM dueño para la lane"
        elif pm in ocupados:
            motivo = "PM ocupado"
        elif activos >= CUPO_TOPE_DEV:
            motivo = "sin cupo"
        else:
            deps = [d for d in _deps_fila(celdas, t) if d not in cerrados]
            rechazo = _congelado(gestion, archivos, t)
            choque = sorted(archivos & set(curso))
            if deps:
                motivo = "dependencia abierta: " + ", ".join(deps)
            elif rechazo:
                motivo = rechazo
            elif choque:
                motivo = "solapa con " + ", ".join(sorted(curso[choque[0]])) + " en curso"
            elif archivos & archivos_pr.get(pm, set()):
                motivo = "solapa con PR abierta de " + pm
            elif not archivos:
                motivo = "sin archivos declarados"
        resultado.append({"ticket": t, "pm": pm, "files": sorted(archivos), "motivo": motivo})
    return resultado


def _pm_de_lane(lane: str, pms: list[str]) -> str | None:
    """Buzon dueno de la lane (celda Lane del STATUS), o None.

    La lane es `pm/<linea>` (asi la escribe el tablero) y el buzon `PM-...`:
    `pm/ejecutable` es de `PM-ejecutable`. Sin `pm/` no se adivina: solo vale
    si nombra un buzon tal cual. Comparacion insensible a mayusculas.
    """
    token = re.split(r"[\s(]", (lane or "").strip(), maxsplit=1)[0]
    m = re.match(r"(?i)pm[/-](.+)", token)
    candidatos = [f"PM-{m.group(1)}"] if m else [token]
    bajos = {p.lower(): p for p in pms}
    for cand in candidatos:
        if cand.lower() in bajos:
            return bajos[cand.lower()]
    return None


def _entregas_abiertas(root: str) -> list[tuple[str, str, dict, str | None, str | None]]:
    """(id, ruta, recibo, pm, ticket) de cada `.lanzar/*.delivery` no final.

    Final = closed, superseded o descartado (un PR registrado vive en un
    recibo delivered: sin PR registrado no hay entrega abierta con pr).
    El pm sale del lanzamiento (`.lanzar/log` por id) o, sin el, de la linea
    del recibo; el ticket sale del lanzamiento.
    """
    from inbox import launch_records  # perezoso: inbox importa lanzables
    try:
        registros = {e.get("id"): e for e in launch_records(root)}
    except Exception:
        registros = {}
    duenas: dict[str, str] = {}
    try:
        rutas = sorted(glob.glob(os.path.join(root, ".lineas", "*.json")))
    except OSError:
        rutas = []
    for path in rutas:
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if (isinstance(datos, dict) and datos.get("status", "open") == "open"
                and datos.get("linea") and datos.get("pm")):
            duenas[datos["linea"]] = datos["pm"]
    abiertas = []
    for path in sorted(glob.glob(os.path.join(root, ".lanzar", "*.delivery"))):
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if datos.get("status") in ("closed", "superseded", "descartado"):
            continue
        pid = os.path.basename(path)[:-len(".delivery")]
        entry = registros.get(datos.get("id", pid)) or {}
        pm = entry.get("pm") or duenas.get(datos.get("linea"))
        abiertas.append((datos.get("id", pid), path, datos, pm,
                         entry.get("ticket")))
    return abiertas


def _archivos_pr_por_pm(gestion: str, abiertas: list) -> dict[str, set[str]]:
    """Archivos de los tickets con PR registrado, por PM dueno.

    Sirve para el choque de lanzables: un ticket pendiente que toque un
    archivo del PR abierto de su linea no es lanzable mientras el PR siga
    abierto (se congela la linea, no el trabajo).
    """
    por_pm: dict[str, set[str]] = {}
    for _pid, _path, datos, pm, ticket in abiertas:
        if "pr" not in datos or not pm or not ticket:
            continue
        por_pm.setdefault(pm, set()).update(_archivos_ticket(gestion, ticket)[1])
    return por_pm
