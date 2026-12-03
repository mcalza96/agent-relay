#!/usr/bin/env python3
"""Elegibilidad de tickets: la UNICA lista `lanzables(gestion)` (CUPO-OCIOSO R2/R4).

Por cada fila `open`/`pending` del tablero devuelve `{ticket, pm, files, motivo}`;
`motivo` None = lanzable ya. Bloquean, en este orden: marca «NO lanzar»,
dependencia abierta, congelamiento, solape con línea abierta, trabajo sin
integrar y sin archivos; el cupo va al final. El único tope es MAX_GLOBAL:
un PM con un dev corriendo sigue teniendo lanzables (dueño 2026-11-23,
CUPO-REAL: fuera el tope de un dev por PM). La consumen el aviso de `check`,
el cupo ocioso y el lanzador (F2): no hay otra funcion ni otra lista.

`inbox.py` importa lo que necesita de aqui. Los insumos que siguen en `inbox.py`
(parseo de STATUS, buzones y registros de lanzamiento) se traen con import
perezoso, el mismo patron que `_filas_status` usa con `cierre_auto`.
"""
from __future__ import annotations

import datetime
import fnmatch
import glob
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time

import core.thresholds as umbrales
from core import receipt_contract
from core.records import (MAX_GLOBAL, REGISTRO_SESIONES, congelado as _congelado,  # CORTE-CAPAS-BOARD: capa 0
                          pedidos_vivos_por_linea, puede_lanzar, sesiones)
from core.roles import es_buzon_gestionado  # CORTE-CAPAS-BOARD: la regla vive en core

def _linea_verde(gestion: str, linea: str) -> bool:
    """`linea-verde:` (HITOS-DECLARADOS): el head de la línea tiene evidencia verde en el libro.

    MAIN-ROJO-UNA-REGLA: lee `evidencia_verde`; sin línea, repo o git no hay evidencia (False).
    """
    try:
        import core.projects as proyectos
        from worktree import evidence as evidencia
        from worktree.state import git, line
        repo = next((e["repo"] for e in proyectos.leer().values()
                     if os.path.realpath(e.get("gestion", "")) == os.path.realpath(gestion)), None)
        branch = line(os.path.join(gestion, "inbox"), linea).get("branch") if repo else None
        head = git(repo, "rev-parse", f"refs/heads/{branch}") if branch else None
        return bool(head and evidencia.evidencia_verde(repo, git(repo, "rev-parse", f"{head}^{{tree}}")))
    except Exception:
        return False


# Dependencias y elegibilidad (antes en inbox.py; viven con la funcion unica).
DEP_RE = re.compile(r"\b[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+\b")  # IDs en Depends on
DEP_CAMPO_RE = re.compile(r"\bdepende\s*:\s*(.+)", re.IGNORECASE)  # `depende: T1, T2`
NO_LANZAR_RE = re.compile(r"\b(?:no|sin)\s+lanzar\b|\bno\s+se\s+lanza\b", re.IGNORECASE)

# HITOS-DECLARADOS: campos nuevos en la celda de `depende:`, separados por `;`.
ESPERA_RE = re.compile(r"(?:^|;)\s*espera\s*:\s*([^;]*)", re.IGNORECASE)
AVISAR_RE = re.compile(r"(?:^|;)\s*al-cumplirse\s*:\s*(avisar:[A-Za-z0-9_-]+)\b", re.IGNORECASE)
COND_RE = {
    "merge": re.compile(r"merge:#(\d+)\Z", re.IGNORECASE),
    "decision": re.compile(r"decision:([A-Za-z0-9][\w-]*)\Z", re.IGNORECASE),
    "linea-verde": re.compile(r"linea-verde:([A-Za-z0-9][\w-]*)\Z", re.IGNORECASE),
    "hora": re.compile(r"hora:((?:[01]\d|2[0-3]):[0-5]\d)\Z", re.IGNORECASE),
    "cerrados": re.compile(r"cerrados:([A-Za-z0-9_*?\[\]-]+)\Z", re.IGNORECASE),
}
_DECISION_TOMADA_RE = re.compile(
    r"estado\s*:\s*(?:cumplida|vigente|tomada)\b|in force|OK del dueño|\[decisión-dueño\]",
    re.IGNORECASE)


def _campo(celdas: list[str], rx) -> str:
    m = rx.search(celdas[2] if len(celdas) > 2 else "")
    return m.group(1).strip() if m else ""


def _sin_campos(texto: str) -> str:
    """Saca los campos nuevos: `depende:` sigue leyendo solo dependencias."""
    return re.sub(r"(?:^|;)\s*(?:espera|al-cumplirse)\s*:\s*[^;]*", "", texto or "")


def _hora_local() -> datetime.datetime:
    """Ahora local con fecha: `hora:HH:MM` se ancla al día de la pasada."""
    return datetime.datetime.now().astimezone()


def _decision_tomada(gestion: str, id: str) -> bool:
    """Decisión tomada en `decisiones/` o directiva en `focus/` que la cite."""
    for base in ("decisiones", "focus"):
        for ruta in glob.glob(os.path.join(gestion, base, "**", "*.md"), recursive=True):
            try:
                with open(ruta, encoding="utf-8") as f:
                    texto = f.read()
            except OSError:
                continue
            if (id in os.path.basename(ruta) or re.search(rf"\b{re.escape(id)}\b", texto)) \
                    and _DECISION_TOMADA_RE.search(texto):
                return True
    return False


def _estado_cond(gestion: str, cond: str, por_ticket: dict, cerrados: set,
                 root: str) -> bool | None:
    """True cumplida, False pendiente, None inválida (fail-closed)."""
    for nombre, rx in COND_RE.items():
        m = rx.fullmatch(cond)
        if not m:
            continue
        valor = m.group(1)
        if nombre == "merge":
            from messaging.to_owner import prs_mergeadas  # perezoso: el root es del buzón
            return int(valor) in prs_mergeadas(root)
        if nombre == "decision":
            return _decision_tomada(gestion, valor)
        if nombre == "linea-verde":
            return _linea_verde(gestion, valor)
        if nombre == "hora":
            # Anclada a la fecha del día: `hora:HH:MM` es del MISMO día. Si el
            # día cambia, la condición vuelve a pendiente en la próxima pasada.
            ahora = _hora_local()
            objetivo = ahora.replace(hour=int(valor[:2]), minute=int(valor[3:]),
                                     second=0, microsecond=0)
            return ahora >= objetivo
        from board.archive import _tickets_de_status
        afectados = {t for t in set(por_ticket) | _tickets_de_status(gestion)[0]
                     if fnmatch.fnmatchcase(t, valor)}
        return bool(afectados) and afectados <= cerrados
    return None


def _hitos(gestion: str, celdas: list[str], por_ticket: dict, cerrados: set,
           root: str) -> tuple[list[str], list[str], str]:
    """(pendientes, cumplidas, avisar), en el único punto donde se evalúa `depende:`."""
    pendientes, cumplidas = [], []
    for cond in _campo(celdas, ESPERA_RE).split(","):
        cond = cond.strip()
        if not cond:
            continue
        ok = _estado_cond(gestion, cond, por_ticket, cerrados, root)
        if ok is None:
            pendientes.append(f"espera: condición inválida {cond}")
        elif ok:
            cumplidas.append(cond)
        else:
            pendientes.append(f"espera: {cond}")
    return pendientes, cumplidas, _campo(celdas, AVISAR_RE)


def _avisar_cumplidas(root: str, fila: dict, enviar=None) -> bool:
    """Un [encargo] por ticket y condición: la marca durable evita el doble aviso."""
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


_LINEA_DECLARADA_RE = re.compile(r"\*\*Línea:\*\*\s*([A-Za-z0-9][A-Za-z0-9._-]*)")


def _ruta_relativa(gestion: str, ruta: str, repo: str | None = None) -> str:
    """Files y diff a la misma raíz: relativa al repo (M-2124, rutas absolutas)."""
    limpia = receipt_contract.ruta_normal(ruta)
    if not os.path.isabs(limpia):
        return limpia
    raiz = repo or _repo_de(gestion)
    if raiz:
        try:
            rel = os.path.relpath(os.path.realpath(limpia), os.path.realpath(raiz))
            if rel != ".." and not rel.startswith("../"):
                return receipt_contract.ruta_normal(rel)
        except (OSError, ValueError):
            pass
    return limpia.lstrip("/")


def _datos_ticket(gestion: str, ticket: str) -> tuple[bool, set[str], str | None]:
    """(encontrado, Files, `**Línea:**` de la cabecera), en una sola lectura.

    Sin archivos declarados = conjunto vacio (no se adivina). NO se infiere nada
    de la prosa: solo backticks con `/` dentro de `## Files`, más el que abre
    un ítem (p. ej. `.gitignore`): un archivo de la raíz no tiene `/` (M-4268, M-4277).
    Sin `**Línea:**`, línea None: la PR es por pedido, no por defecto en la línea del PM.
    """
    rutas = sorted(glob.glob(os.path.join(gestion, "epic-*", "tickets", ticket + ".md")))
    if not rutas:
        return False, set(), None
    try:
        with open(rutas[0], encoding="utf-8") as f:
            texto = f.read()
    except OSError:
        return False, set(), None
    dentro, archivos, declarada = False, set(), None
    for linea in texto.splitlines():
        if declarada is None:
            m = _LINEA_DECLARADA_RE.search(linea)
            if m:
                declarada = m.group(1)
        if re.match(r"##\s+Files\b", linea):
            dentro = True
            continue
        if dentro and re.match(r"##\s+", linea):
            break
        if dentro:
            primero = re.match(r"\s*[-*]\s+`([^`\s]+)`", linea)
            for m in re.findall(r"`([^`]+)`", linea):
                if "/" in m or (primero and m == primero.group(1)):
                    archivos.add(_ruta_relativa(gestion, m.strip()))
    return True, archivos, declarada


def _archivos_ticket(gestion: str, ticket: str) -> tuple[bool, set[str]]:
    """Solo Files, para los llamadores que no necesitan la línea declarada."""
    return _datos_ticket(gestion, ticket)[:2]


def _linea_ticket(gestion: str, ticket: str) -> str | None:
    """La línea que el ticket declara; None si no la declara."""
    return _datos_ticket(gestion, ticket)[2]


_PROMPT_DEV_RE = re.compile(r"^##\s+Prompt\s+dev\s*$", re.IGNORECASE)
_TO_RE = re.compile(r"^TO:[ \t]+\S", re.IGNORECASE)


def prompt_dev(gestion: str, ticket: str) -> str | None:
    """Cuerpo de `## Prompt dev` del ticket, con su `TO:`; None si no sirve.

    El barrido lanza sin turno del PM solo cuando el TICKET trae el prompt: se
    lee del mismo archivo que `_datos_ticket`, sin segunda fuente. Sin `TO:` no
    hay destinatario y el prompt no es autocontenido (prompts.md, regla 5).
    """
    rutas = sorted(glob.glob(os.path.join(gestion, "epic-*", "tickets", ticket + ".md")))
    if not rutas:
        return None
    try:
        with open(rutas[0], encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return None
    dentro, cuerpo = False, []
    for linea in lineas:
        if _PROMPT_DEV_RE.match(linea.strip()):
            dentro = True
            continue
        if dentro and re.match(r"^##\s+", linea.strip()):
            break
        if dentro:
            cuerpo.append(linea)
    while cuerpo and not cuerpo[0].strip():
        cuerpo.pop(0)
    while cuerpo and not cuerpo[-1].strip():
        cuerpo.pop()
    if not cuerpo or not _TO_RE.match(cuerpo[0].strip()):
        return None
    if not any(linea.strip() for linea in cuerpo[1:]):  # TO: solo no es autocontenido
        return None
    return "\n".join(cuerpo) + "\n"


def exigir_sesion_pm(root: str, pm: str, project: str) -> None:
    """Un PM sin sesión registrada se crea la suya; antes lo frenaba `open_line`.

    Con PR por pedido `lanzar` ya no abre la línea del PM, así que el candado de
    identidad se mantiene aquí, en el mismo camino que antes llegaba a `open_line`.
    """
    registrados = sesiones(root)
    if not registrados or pm in registrados:
        return  # sin registro de sesiones no hay identidad que exigir
    from core import turn  # perezoso: sin importar inbox
    alta = turn.cita_para(project, "wake", "--pm", root, pm, "--repo", project)
    raise ValueError(f"{pm} no tiene sesión registrada en {os.path.join(root, REGISTRO_SESIONES)}. "
                     f"Créala tú, no se le pide al dueño: {alta}")


def _diff_linea(linea: dict) -> set[str]:
    """Archivos que la rama de la línea cambió contra origin/main (vacío si git falla)."""
    if not linea.get("project"):
        return set()
    try:
        r = subprocess.run(["git", "-C", linea["project"], "diff", "--name-only",
                            "--no-renames", f"origin/main...{linea['branch']}"],
                           capture_output=True, text=True, timeout=20)
    except (OSError, KeyError, subprocess.SubprocessError):
        return set()
    if r.returncode != 0:
        return set()
    return {_ruta_relativa("", l, linea["project"]) for l in r.stdout.splitlines() if l.strip()}


def _sha_rama(repo: str, rama: str) -> str | None:
    """Punta de la rama como sha: el diff entre dos commits es inmutable."""
    try:
        r = subprocess.run(["git", "-C", repo, "rev-parse", "--verify", f"{rama}^{{commit}}"],
                           capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.SubprocessError):
        return None
    return r.stdout.strip() if r.returncode == 0 and r.stdout.strip() else None


def _ruta_diff_memo(clave: tuple) -> str:
    digesto = hashlib.sha256(json.dumps(clave, sort_keys=True).encode()).hexdigest()
    return os.path.join(tempfile.gettempdir(), "agent-relay-diff-memo", digesto[:24] + ".json")


def _diff_guardado(clave: tuple, consultar) -> set[str]:
    """Memo en disco por par de shas; sin git fallido se guarda la foto del diff."""
    path = _ruta_diff_memo(clave)
    try:
        with open(path, encoding="utf-8") as f:
            return set(json.load(f))
    except (OSError, ValueError, TypeError):
        pass
    archivos = consultar()
    if archivos is not None:
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w", encoding="utf-8") as f:
                json.dump(sorted(archivos), f)
        except OSError:
            pass
    return archivos if archivos is not None else set()


def _diff_pedido(entry: dict, gestion: str) -> set[str]:
    """Diff del pedido: `base...rama` (memo por par de shas) + `git status` del worktree."""
    repo = entry.get("project")
    if not repo:
        return set()
    archivos = set()
    if entry.get("base") and entry.get("branch"):
        base = entry["base"]
        rama = _sha_rama(repo, entry["branch"]) or entry["branch"]
        clave = (os.path.realpath(repo), base, rama)

        def consultar():
            try:
                r = subprocess.run(["git", "-C", repo, "diff", "--name-only", "--no-renames",
                                    f"{base}...{rama}"], capture_output=True, text=True, timeout=20)
            except (OSError, subprocess.SubprocessError):
                return None
            if r.returncode != 0:
                return None
            return {linea.split(" -> ")[-1].strip().strip('"')
                    for linea in r.stdout.splitlines() if linea.strip()}

        archivos |= {_ruta_relativa(gestion, ruta, repo)
                     for ruta in _diff_guardado(clave, consultar) if ruta}
    if entry.get("directory"):
        try:
            r = subprocess.run(["git", "-C", entry["directory"], "status", "--porcelain"],
                               capture_output=True, text=True, timeout=20)
        except (OSError, subprocess.SubprocessError):
            return archivos
        if r.returncode == 0:
            for linea in r.stdout.splitlines():
                ruta = linea[3:].split(" -> ")[-1].strip().strip('"')
                if ruta:
                    archivos.add(_ruta_relativa(gestion, ruta, repo))
    return archivos


def _ruta_demanda_memo(gestion: str) -> str:
    digesto = hashlib.sha256(os.path.realpath(gestion).encode()).hexdigest()
    return os.path.join(tempfile.gettempdir(), "agent-relay-demanda-memo",
                        digesto[:24] + ".json")


def escribir_demanda(gestion: str, *, turno: int | None = None, ahora=None) -> bool:
    """El barrido anota en cada pasada si la gestión tiene ALGO lanzable.

    Evaluación perezosa: `any` corta en el primer lanzable, sin calcular la
    lista ni mirar el cupo. Best-effort: un fallo al escribir no tumba el
    barrido; el lector es fail-closed si el archivo no está.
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
    """Demanda de otra gestión según el archivo del barrido.

    Vigencia de a lo más una pasada: el turno del fondo no puede estar más de
    una vuelta adelante y el sello no puede superar `barrido_intervalo_s`.
    Fail-closed: sin archivo, vencido o ilegible = hay demanda.
    """
    path = _ruta_demanda_memo(gestion)
    try:
        with open(path, encoding="utf-8") as f:
            dato = json.load(f)
        if (dato.get("gestion") != os.path.realpath(gestion)
                or not isinstance(dato.get("ts"), (int, float))
                or not isinstance(dato.get("turno"), int)):
            return True
        if (time.time() if ahora is None else ahora) - dato["ts"] > umbrales.barrido_intervalo_s:
            return True
        import core.projects as proyectos  # perezoso: el turno del fondo vive en el registro
        if proyectos.turno_actual() - dato["turno"] > 1:
            return True
        return bool(dato.get("demanda"))
    except (OSError, ValueError, TypeError):
        return True


def _repo_de(gestion: str) -> str:
    """Repo registrado para esta gestión, o '' si no aplica."""
    import core.projects as proyectos
    g = os.path.realpath(gestion)
    return next((e["repo"] for e in proyectos.leer().values()
                 if os.path.realpath(e.get("gestion", "")) == g), "")


def _registros_por_linea(gestion: str) -> set[str]:
    """REGISTROS-POR-LINEA: Files que no bloquean choque ni congelamiento."""
    repo = _repo_de(gestion)
    return receipt_contract.registros_por_linea(repo) if repo else set()


def _topes_de(gestion: str) -> tuple[str, dict[str, int]]:
    """(repo, `ruta:tope`) de las entradas R5 de `frontera.txt`; ('', {}) si no aplica."""
    from core.records import parse_deuda  # CORTE-CAPAS-BOARD: capa 0
    repo = _repo_de(gestion)
    if not repo:
        return "", {}
    try:
        with open(os.path.join(repo, "scripts", "frontera.txt"), encoding="utf-8") as f:
            deuda = parse_deuda(f.read())
    except (OSError, ValueError):
        return "", {}
    return repo, {ruta: int(detalle) for (regla, ruta, detalle) in deuda
                  if regla == "R5" and detalle.isdigit()}


def _alertas_margen(repo: str, topes: dict[str, int], archivos: set[str]) -> list[str]:
    """Aviso por archivo de Files con margen (tope - lineas) bajo el umbral."""
    alertas = []
    for archivo in sorted(archivos):
        ruta = archivo.removeprefix("./")
        tope = topes.get(ruta)
        if tope is None:
            continue
        try:
            with open(os.path.join(repo, ruta), encoding="utf-8") as f:
                actual = len(f.read().splitlines())
        except OSError:
            continue
        margen = tope - actual
        if margen < umbrales.margen_alerta:
            alertas.append(f"{ruta}: {actual} lineas, tope {tope} (margen {margen})")
    return alertas


def _integrados_en_linea(root: str, tickets, lineas, indice=None, lector=None) -> set[str]:
    """Tickets integrados en alguna línea activa de `lineas`."""
    from worktree.state import _line_path  # perezoso: dw.entrega importa lanzables
    from messaging.mailbox import _linea_activa  # perezoso: inbox importa lanzables
    from board.status import recibos  # perezoso: status importa dw.entrega
    memo = lector
    integrados = set()
    for linea in lineas:
        if not linea:
            continue
        try:
            datos = json.loads(_line_path(root, linea).read_text())
        except (OSError, ValueError):
            continue
        if memo is not None:
            activa = memo.veredicto(datos.get("project") or "",
                                    datos.get("branch") or "",
                                    datos.get("base")) is None
        else:
            activa = _linea_activa(datos)
        if not activa:
            continue
        integrados |= {t for t in tickets
                       if any(r.get("linea") == linea and r.get("linea_integrada")
                              for _, r, _ in recibos(t, root, indice))}
    return integrados


def _linea_llena(root: str, nombre: str) -> bool:
    """¿La línea llegó al tope de 5 pedidos integrados? Mismo recibo que `dw.lineas`."""
    from core.records import TOPE_LINEA, line_requests as _line_requests  # CORTE-CAPAS-BOARD: capa 0
    return sum(1 for d in _line_requests(root, nombre) if d.get("linea_integrada")) >= TOPE_LINEA


def lanzables_y_oportunidades_datos(filas: list[tuple[str, str, list[str]]],
                                     root: str | None = None, lineas=(),
                                     *, entry: dict | None = None,
                                     gestion: str | None = None, indice=None,
                                      lector=None):
    """Mapa comun de tickets: por_ticket + cerrados (filas closed y integrados en línea).

    PREDECESOR-EN-LINEA: el conjunto `cerrados` se amplía solo con los
    predecesores integrados en la línea abierta del pedido que se lanza; en otra
    línea o sin línea rige la regla de hoy.
    """
    from messaging.mailbox import _empieza, _estado  # perezoso: inbox importa lanzables
    if gestion is not None:
        root = os.path.join(gestion, "inbox")
    if entry is not None:
        lineas = [entry["linea"]] if entry.get("linea") else []
    por_ticket: dict[str, list] = {}
    for epic, ticket, celdas in filas:
        por_ticket.setdefault(ticket, []).append((epic, celdas))
    cerrados = {t for t, cs in por_ticket.items()
                if all(_empieza(_estado(c), "closed") for _, c in cs)}
    if root:
        # PREDECESOR-EN-LINEA: el mismo conjunto `cerrados`, ampliado solo para
        # las líneas abiertas que se pasan. Sin línea, queda la regla de hoy.
        cerrados |= _integrados_en_linea(root, por_ticket, lineas, indice, lector)
        from board.archive import _tickets_de_status  # PODA-LANZAR archiva las closed: siguen cerradas; la fila viva gana
        cerrados |= _tickets_de_status(os.path.dirname(root))[0] - set(por_ticket)
    return por_ticket, cerrados


_lanzables_y_oportunidades_datos = lanzables_y_oportunidades_datos  # alias interno


def _deps_fila(celdas: list[str], ticket: str) -> list[str]:
    """Dependencias de una fila: campo `depende: T1, T2` en Depends on.

    El campo explicito gana; sin el, queda el parseo historico de la prosa
    (`DEP_RE`) para no romper las filas que aun no se migran. Una dependencia
    esta abierta mientras su fila no este `closed` ni `dropped` (lo decide quien llama).
    """
    texto = _sin_campos(celdas[2] if len(celdas) > 2 else "")
    m = DEP_CAMPO_RE.search(texto)
    if not m:
        return sorted({d for d in DEP_RE.findall(texto) if d != ticket})
    deps = []
    for parte in re.split(r"[,;]", m.group(1)):
        tok = re.match(r"\s*([A-Z][A-Z0-9]*(?:-[A-Z0-9]+)*)\b", parte)
        if tok and tok.group(1) != ticket:
            deps.append(tok.group(1))
    return sorted(set(deps))


def dependencias_abiertas(gestion: str, ticket: str) -> list[str]:
    """Dependencias aún abiertas de `ticket`, desde la única fuente del tablero.

    Superficie pública para el lanzador/barrido: el motor recibe esta lista ya
    resuelta en el `entry`, así que no necesita importar `board` (la arista
    worktree → board no existe). Mismo conjunto `cerrados` que `lanzables`:
    filas closed y tickets archivados; sin abrir recibos ni lanzar git.
    """
    from messaging.mailbox import filas_status  # M-2354: puerto público de la fachada
    from board.archive import tickets_de_status  # M-2354: puerto público del dueño

    def abierta(celdas: list[str], *prefs: str) -> bool:
        estado = celdas[3].strip().lower() if len(celdas) > 3 else ""
        return any(estado.startswith(p) for p in prefs)

    por_ticket: dict[str, list[list[str]]] = {}
    for _epic, id_ticket, celdas in filas_status(gestion):
        por_ticket.setdefault(id_ticket, []).append(celdas)
    cerrados = {t for t, celdas in por_ticket.items()
                if all(abierta(c, "closed") for c in celdas)}
    cerrados |= tickets_de_status(gestion)[0] - set(por_ticket)
    vivas = [cs for cs in por_ticket.get(ticket, ())
             if abierta(cs, "open", "pending")]
    if not vivas:
        return []
    return [d for d in _deps_fila(vivas[0], ticket) if d not in cerrados]


def _iter_sin_cupo(gestion: str, lector=None):
    """Motivos sin cupo, fila por fila: `any` corta en el primer lanzable.

    Sin `puede_lanzar`, sin recursión. El índice se comparte con
    `estado_derivado` (vía `_filas_status`) y se pasa explícito a
    `_integrados_en_linea` y a `siguiente_parte`. Con `lector` ninguna fuente
    se abre dos veces; sin él se abre un memo para esta pasada.
    """
    from worktree import state_store as motor  # perezoso: el memo vive en el motor
    from board.status import con_indice_recibos  # perezoso: status importa cierre_auto

    memo = lector if lector is not None else motor.MemoLectura(gestion)
    indice = memo.indice(gestion)
    with con_indice_recibos(indice):
        yield from _evaluar_con_indice(gestion, indice, memo)


def _evaluar_sin_cupo(gestion: str, lector=None) -> list[dict]:
    """La lista completa, para quien necesita todas las filas (panel y cupo)."""
    return list(_iter_sin_cupo(gestion, lector))


def _evaluar_con_indice(gestion: str, indice, lector=None):
    """Generador: el cuerpo de `_iter_sin_cupo` sobre el índice ya construido."""
    from messaging.mailbox import (_empieza, _estado, _filas_status, _lineas_abiertas,
                       mailboxes, pedido_abierto)  # perezoso: inbox importa lanzables
    from board.status import con_indice_recibos  # perezoso: el índice ya está construido
    memo = lector  # lo pasa quien ya abrió el memo del refresco
    root = os.path.join(gestion, "inbox")
    registros = indice.lanzamientos  # una sola lectura del log para toda la pasada
    from worktree import state_store as motor  # perezoso: el motor decide la vida del pedido
    # RECIBO-HUERFANO-SE-RETIRA: esta lista es de lectura; el retiro vive en el
    # barrido (`sweep._barrer`), que lo llama una vez por pasada, antes que aquí.
    with con_indice_recibos(indice):
        filas = memo.filas_status(gestion) if memo is not None else _filas_status(gestion)
    repo, topes = _topes_de(gestion)
    registros_linea = _registros_por_linea(gestion)
    lineas_abiertas = memo.lineas(root) if memo is not None else _lineas_abiertas(root)
    # PREDECESOR-EN-LINEA: `cerrados` no se amplía con todas las líneas abiertas;
    # el candidato suma solo los integrados de SU línea al filtrar dependencias.
    por_ticket, cerrados = _lanzables_y_oportunidades_datos(
        filas, root, indice=indice, lector=memo)
    # DEPENDENCIA-DROPPED: `dropped` es terminal para lanzar, pero `cerrados`
    # es compartido con los avisos de `pendientes`, que siguen ofreciendo
    # limpiar la dependencia de una fila dropped. Se suma solo aquí.
    cerrados_lanzar = cerrados | {
        t for t, cs in por_ticket.items()
        if all(_empieza(_estado(c), "dropped") for _, c in cs)}
    pms = sorted(p for p in set(mailboxes(root)) | set(sesiones(root))
                 if es_buzon_gestionado(p))
    # Una sola fuente de solape: los Files de los tickets con línea abierta y
    # pedido VIVO, indexados por línea. La línea abierta es la verdad (no el
    # texto de la fila); sus tickets salen de la única unión `launch_records` ×
    # línea, que comparten con `pr_watch.lineas_quietas`. El filtro de pedidos
    # vivos vive allí: un nombre reabierto no hereda recibos finales como
    # solapes fantasma. Indexar por línea deja que «una sola línea» se encole
    # en ella y que «varias líneas» siga bloqueado, sin ramas paralelas.
    duenos = {ln["linea"]: ln.get("pm") for ln in lineas_abiertas if ln.get("linea")}
    vivos = pedidos_vivos_por_linea(root, lector=memo)
    solape: dict[str, dict[str, set[str]]] = {}
    for nombre, pedidos in vivos.items():
        if nombre not in duenos:
            continue
        for e in pedidos:
            # DIFF-VIVO: lo que el pedido ya cambió choca aunque su ticket no lo declare.
            t = e.get("ticket") or e.get("id")
            for archivo in _diff_pedido(e, gestion):
                solape.setdefault(archivo, {}).setdefault(nombre, set()).add(t)
            if not e.get("ticket"):
                continue
            for archivo in _archivos_ticket(gestion, e["ticket"])[1]:
                solape.setdefault(archivo, {}).setdefault(nombre, set()).add(t)
    # SOLAPE-DESDE-DIFF: lo que la línea ya cambió cuenta aunque ningún Files lo
    # declare (sin ticket que esperar: el archivo decide la línea); los Files de
    # arriba son solo la pista de lo que aún no parte.
    for ln in lineas_abiertas:
        nombre = ln.get("linea")
        if nombre in duenos:
            for archivo in _diff_linea(ln):
                solape.setdefault(archivo, {}).setdefault(nombre, set())
    integrados = {nombre: _integrados_en_linea(root, por_ticket, [nombre], indice, memo)
                  for nombre in duenos}
    # SOLAPE-SIN-LINEA: la MISMA tabla de solape, con una fuente más. Un pedido
    # vivo SIN línea bloquea sus Files hasta cerrarse. Se alimenta de los
    # registros ya leídos con el MISMO predicado de `pedidos_vivos_por_linea`:
    # un pedido con línea ya está en `solape`, y uno con recibo final o dev
    # muerto no bloquea. Así no se cuenta dos veces ni se reabren los recibos.
    sin_linea: dict[str, set[str]] = {}
    for entry in registros:
        if entry.get("linea") or not entry.get("id"):
            continue
        # El motor decide: terminales y con PR (PR-SIN-LINEA-ABIERTA-YA-NO-FRENA)
        # no bloquean; el resto de pedidos abiertos sí.
        maquina = motor.estado(root, entry, lector=memo)
        if maquina in motor.TERMINALES | motor.CON_PR or not motor.abierto(maquina):
            continue
        otro = entry.get("ticket")
        for archivo in _diff_pedido(entry, gestion):
            sin_linea.setdefault(archivo, set()).add(otro or entry["id"])
        if otro:
            for archivo in _archivos_ticket(gestion, otro)[1]:
                sin_linea.setdefault(archivo, set()).add(otro)

    for t in sorted(t for t, cs in por_ticket.items()
                    if any(_empieza(_estado(c), "open", "pending") for _, c in cs)):
        celdas = next(c for _, c in por_ticket[t]
                      if _empieza(_estado(c), "open", "pending"))
        _, archivos, declarada = _datos_ticket(gestion, t)
        # REGISTROS-POR-LINEA: una entrada por línea se edita en zona distinta;
        # no choca ni congela, pero sigue siendo un Files declarado del ticket.
        tocados = {a for a in archivos
                   if receipt_contract.ruta_normal(a) not in registros_linea}
        pm = _pm_de_lane(celdas[1] if len(celdas) > 1 else "", pms)
        linea = next((n for n, d in sorted(duenos.items()) if d == pm), None)
        motivo = None
        pendientes, cumplidas, aviso = [], [], None
        if NO_LANZAR_RE.search(" ".join(celdas)):
            motivo = "marca «NO lanzar»"
        else:
            abierto = pedido_abierto(root, t, registros=registros)
            if abierto:
                motivo = f"pedido abierto: {abierto}"
            elif pm is None:
                motivo = "sin PM dueño para la lane"
            else:
                import board.status as status  # perezoso: status importa cierre_auto
                siguiente, anterior, dep_parte = status.siguiente_parte(t, gestion, root, indice)
                # Solo la línea del candidato: un predecesor integrado en otra
                # línea abierta no lo vuelve lanzable aquí.
                cerradas_aqui = cerrados_lanzar | integrados.get(linea, set())
                deps = [d for d in _deps_fila(celdas, t) + dep_parte if d not in cerradas_aqui]
                pendientes, cumplidas, aviso = _hitos(
                    gestion, celdas, por_ticket, cerradas_aqui, root)
                rechazo = _congelado(gestion, tocados, t)
                choque = sorted(tocados & (set(solape) | set(sin_linea)))
                if siguiente and not anterior:
                    motivo = "parte anterior sin integrar: " + siguiente
                elif deps:
                    motivo = "dependencia abierta: " + ", ".join(deps)
                elif pendientes:
                    motivo = pendientes[0]
                elif rechazo:
                    motivo = rechazo
                elif choque:
                    por_linea: dict[str | None, set[str]] = {}
                    for a in choque:
                        for nombre, ts in solape.get(a, {}).items():
                            por_linea.setdefault(nombre, set()).update(ts)
                        for otro in sin_linea.get(a, ()):
                            por_linea.setdefault(None, set()).add(otro)
                    if len(por_linea) > 1:
                        nombres = [n if n is not None else "sin línea"
                                   for n in sorted(por_linea, key=lambda n: (n is None, str(n)))]
                        motivo = "solapa en líneas abiertas " + ", ".join(nombres)
                    else:
                        nombre = next(iter(por_linea))
                        espera = sorted(por_linea[nombre] - integrados.get(nombre, set()))
                        if espera:
                            motivo = (f"espera a {espera[0]}" if nombre is None
                                      else f"espera a {espera[0]} en la línea {nombre}")
                        elif nombre is not None and _linea_llena(root, nombre):
                            motivo = f"línea {nombre} llena"
                        elif nombre is not None:
                            # El archivo decide la línea: se encola en ella aunque
                            # la fila diga otro PM.
                            pm = duenos.get(nombre) or pm
                            linea = nombre
                elif not archivos:
                    motivo = "sin archivos declarados"
        yield {"ticket": t, "pm": pm, "files": sorted(archivos),
               "motivo": motivo, "linea": declarada,
               "avisar": aviso if motivo is None else None,
               "cumplidas": cumplidas if motivo is None else [],
               "alertas": _alertas_margen(repo, topes, archivos)}


def lanzables(gestion: str, *, avisar: bool = False, lector=None) -> list[dict]:
    """Única lista: evalúa sin cupo y aplica el cupo como último filtro.

    `avisar=True` lo pide el lanzador: avisa los hitos cumplidos al encolar.
    Con `lector` (o sin él: se abre un memo para esta pasada) cada fuente se lee
    una vez, incluido el conteo del cupo.
    """
    from worktree import state_store as motor  # perezoso: el memo vive en el motor
    memo = lector if lector is not None else motor.MemoLectura(gestion)
    # Una sola evaluación por refresco: la nuestra. La demanda de las demás
    # gestiones la escribió el barrido en su pasada; no se evalúan en vivo.
    resultado = _evaluar_sin_cupo(gestion, memo)
    demanda = lambda g: demanda_de_barrido(g)
    puede, razon = puede_lanzar(gestion, tope=MAX_GLOBAL, tiene_demanda=demanda, lector=memo)
    motivo = None if puede else ("sin cupo" if razon.startswith("sin cupo") else razon)
    if motivo is not None:
        for fila in resultado:
            if fila["motivo"] is None:
                fila["motivo"] = motivo
                fila["avisar"], fila["cumplidas"] = None, []
    if avisar:  # el lanzador: aviso durable una sola vez por ticket y condición
        for fila in resultado:
            try:
                _avisar_cumplidas(os.path.join(gestion, "inbox"), fila)
            except Exception as exc:  # un aviso roto no corta la lista
                print(f"aviso {fila['ticket']}: {exc}", file=sys.stderr)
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


def _entregas_abiertas(root: str, lector=None) -> list[tuple[str, str, dict, str | None, str | None]]:
    """(id, ruta, recibo, pm, ticket) de cada recibo no final de la cola.

    El pm y el ticket salen del lanzamiento en el log de la cola (unica fuente).
    Con `lector` las dueñas salen del memo del refresco, sin releer líneas.
    """
    from worktree.state import FINAL, launch_records, recibos as leer_recibos
    from messaging.mailbox import _linea_activa
    registros = {e.get("id"): e for e in launch_records(root)}

    memo = lector
    duenas: dict[str, str] = {}
    if memo is not None:
        for datos in memo.lineas(root):
            if datos.get("linea") and datos.get("pm"):
                duenas[datos["linea"]] = datos["pm"]
    else:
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
            if (isinstance(datos, dict) and _linea_activa(datos)
                    and datos.get("linea") and datos.get("pm")):
                duenas[datos["linea"]] = datos["pm"]
    abiertas = []
    for pid, datos, path in leer_recibos(root):
        if datos.get("status") in FINAL:
            continue
        entry = registros.get(datos.get("id", pid)) or {}
        pm = entry.get("pm") or duenas.get(datos.get("linea"))
        abiertas.append((pid, str(path), datos, pm, entry.get("ticket")))
    return abiertas
