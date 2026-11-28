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

import glob
import json
import os
import re
import subprocess

import pm_sessions
from linea_roja import linea_roja  # LINEA-ROJA-BLOQUEA: única consulta de rojo del head
import umbrales
from dw.congela import _congelado

# Dependencias y elegibilidad (antes en inbox.py; viven con la funcion unica).
DEP_RE = re.compile(r"\b[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+\b")  # IDs en Depends on
DEP_CAMPO_RE = re.compile(r"\bdepende\s*:\s*(.+)", re.IGNORECASE)  # `depende: T1, T2`
NO_LANZAR_RE = re.compile(r"\b(?:no|sin)\s+lanzar\b|\bno\s+se\s+lanza\b", re.IGNORECASE)

def _archivos_ticket(gestion: str, ticket: str) -> tuple[bool, set[str]]:
    """(encontrado, rutas en backticks de la seccion Files del ticket).

    Sin archivos declarados = conjunto vacio (no se adivina). NO se infiere nada
    de la prosa: solo backticks con `/` dentro de `## Files`, más el que abre
    un ítem (p. ej. `.scrum.toml`): un archivo de la raíz no tiene `/` (M-4268, M-4277).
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
            primero = re.match(r"\s*[-*]\s+`([^`\s]+)`", linea)
            for m in re.findall(r"`([^`]+)`", linea):
                if "/" in m or (primero and m == primero.group(1)):
                    archivos.add(m.strip())
    return True, archivos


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
    return {l for l in r.stdout.splitlines() if l.strip()} if r.returncode == 0 else set()


def _topes_de(gestion: str) -> tuple[str, dict[str, int]]:
    """(repo, `ruta:tope`) de las entradas R5 de `frontera.txt`; ('', {}) si no aplica."""
    import frontera
    import proyectos
    g = os.path.realpath(gestion)
    repo = next((e["repo"] for e in proyectos.leer().values()
                 if os.path.realpath(e.get("gestion", "")) == g), None)
    if not repo:
        return "", {}
    try:
        with open(os.path.join(repo, "scripts", "frontera.txt"), encoding="utf-8") as f:
            deuda = frontera.parse_deuda(f.read())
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


def _integrados_en_linea(root: str, tickets, lineas, indice=None) -> set[str]:
    """Tickets integrados en alguna línea activa de `lineas`."""
    from dw.nucleo import _line_path  # perezoso: dw.entrega importa lanzables
    from inbox import _linea_activa  # perezoso: inbox importa lanzables
    from status import recibos  # perezoso: status importa dw.entrega
    integrados = set()
    for linea in lineas:
        if not linea:
            continue
        try:
            if not _linea_activa(json.loads(_line_path(root, linea).read_text())):
                continue
        except (OSError, ValueError):
            continue
        integrados |= {t for t in tickets
                       if any(r.get("linea") == linea and r.get("linea_integrada")
                              for _, r, _ in recibos(t, root, indice))}
    return integrados


def _linea_llena(root: str, nombre: str) -> bool:
    """¿La línea llegó al tope de 5 pedidos integrados? Mismo recibo que `dw.lineas`."""
    from dw.lineas import TOPE_LINEA, _line_requests  # perezoso: dw.lineas importa lanzables
    return sum(1 for d in _line_requests(root, nombre) if d.get("linea_integrada")) >= TOPE_LINEA


def _lanzables_y_oportunidades_datos(filas: list[tuple[str, str, list[str]]],
                                     root: str | None = None, lineas=(),
                                     *, entry: dict | None = None,
                                     gestion: str | None = None, indice=None):
    """Mapa comun de tickets: por_ticket + cerrados (filas closed y integrados en línea).

    PREDECESOR-EN-LINEA: el conjunto `cerrados` se amplía solo con los
    predecesores integrados en la línea abierta del pedido que se lanza; en otra
    línea o sin línea rige la regla de hoy.
    """
    from inbox import _empieza, _estado  # perezoso: inbox importa lanzables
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
        cerrados |= _integrados_en_linea(root, por_ticket, lineas, indice)
        from archivar import _tickets_de_status  # PODA-LANZAR archiva las closed: siguen cerradas; la fila viva gana
        cerrados |= _tickets_de_status(os.path.dirname(root))[0] - set(por_ticket)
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


def _evaluar_sin_cupo(gestion: str) -> list[dict]:
    """Motivos sin cupo: una sola lectura de recibos para toda la evaluación.

    La usan `lanzables` y `_tiene_demanda`; sin `puede_lanzar`, sin recursión.
    El índice se comparte con `estado_derivado` (vía `_filas_status`) y se pasa
    explícito a `_integrados_en_linea` y a `siguiente_parte`.
    """
    from dw.nucleo import IndiceRecibos  # perezoso: dw.nucleo no importa lanzables
    from status import con_indice_recibos  # perezoso: status importa cierre_auto

    indice = IndiceRecibos(os.path.join(gestion, "inbox"))
    with con_indice_recibos(indice):
        return _evaluar_con_indice(gestion, indice)


def _evaluar_con_indice(gestion: str, indice) -> list[dict]:
    """El cuerpo de `_evaluar_sin_cupo` sobre el índice ya construido."""
    from inbox import (_empieza, _estado, _filas_status, _lineas_abiertas,
                       mailboxes)  # perezoso: inbox importa lanzables
    from pr_watch import pedidos_vivos_por_linea  # perezoso: pr_watch importa inbox, que importa lanzables
    root = os.path.join(gestion, "inbox")
    registros = indice.lanzamientos  # una sola lectura del log para toda la pasada
    filas = _filas_status(gestion)
    repo, topes = _topes_de(gestion)
    lineas_abiertas = _lineas_abiertas(root)
    # PREDECESOR-EN-LINEA: `cerrados` no se amplía con todas las líneas abiertas;
    # el candidato suma solo los integrados de SU línea al filtrar dependencias.
    por_ticket, cerrados = _lanzables_y_oportunidades_datos(filas, root, indice=indice)
    pms = sorted(p for p in set(mailboxes(root)) | set(pm_sessions.registry(root))
                 if pm_sessions.managed(p))
    # Una sola fuente de solape: los Files de los tickets con línea abierta y
    # pedido VIVO, indexados por línea. La línea abierta es la verdad (no el
    # texto de la fila); sus tickets salen de la única unión `launch_records` ×
    # línea, que comparten con `pr_watch.lineas_quietas`. El filtro de pedidos
    # vivos vive allí: un nombre reabierto no hereda recibos finales como
    # solapes fantasma. Indexar por línea deja que «una sola línea» se encole
    # en ella y que «varias líneas» siga bloqueado, sin ramas paralelas.
    duenos = {ln["linea"]: ln.get("pm") for ln in lineas_abiertas if ln.get("linea")}
    vivos = pedidos_vivos_por_linea(root)
    solape: dict[str, dict[str, set[str]]] = {}
    for nombre, pedidos in vivos.items():
        if nombre not in duenos:
            continue
        for e in pedidos:
            t = e.get("ticket")
            if not t:
                continue
            for archivo in _archivos_ticket(gestion, t)[1]:
                solape.setdefault(archivo, {}).setdefault(nombre, set()).add(t)
    # SOLAPE-DESDE-DIFF: lo que la línea ya cambió cuenta aunque ningún Files lo
    # declare (sin ticket que esperar: el archivo decide la línea); los Files de
    # arriba son solo la pista de lo que aún no parte.
    for ln in lineas_abiertas:
        nombre = ln.get("linea")
        if nombre in duenos:
            for archivo in _diff_linea(ln):
                solape.setdefault(archivo, {}).setdefault(nombre, set())
    integrados = {nombre: _integrados_en_linea(root, por_ticket, [nombre], indice)
                  for nombre in duenos}

    resultado = []
    for t in sorted(t for t, cs in por_ticket.items()
                    if any(_empieza(_estado(c), "open", "pending") for _, c in cs)):
        celdas = next(c for _, c in por_ticket[t]
                      if _empieza(_estado(c), "open", "pending"))
        _, archivos = _archivos_ticket(gestion, t)
        pm = _pm_de_lane(celdas[1] if len(celdas) > 1 else "", pms)
        linea = next((n for n, d in sorted(duenos.items()) if d == pm), None)
        motivo = None
        roja = linea_roja(gestion, linea) if linea else None  # LINEA-ROJA-BLOQUEA
        if roja:
            motivo = roja
        elif NO_LANZAR_RE.search(" ".join(celdas)):
            motivo = "marca «NO lanzar»"
        else:
            from inbox import pedido_abierto  # perezoso: inbox importa lanzables
            abierto = pedido_abierto(root, t, registros=registros)
            if abierto:
                motivo = f"pedido abierto: {abierto}"
            elif pm is None:
                motivo = "sin PM dueño para la lane"
            else:
                import status  # perezoso: status importa cierre_auto
                siguiente, anterior, dep_parte = status.siguiente_parte(t, gestion, root, indice)
                # Solo la línea del candidato: un predecesor integrado en otra
                # línea abierta no lo vuelve lanzable aquí.
                cerradas_aqui = cerrados | integrados.get(linea, set())
                deps = [d for d in _deps_fila(celdas, t) + dep_parte if d not in cerradas_aqui]
                rechazo = _congelado(gestion, archivos, t)
                choque = sorted(archivos & set(solape))
                if siguiente and not anterior:
                    motivo = "parte anterior sin integrar: " + siguiente
                elif deps:
                    motivo = "dependencia abierta: " + ", ".join(deps)
                elif rechazo:
                    motivo = rechazo
                elif choque:
                    por_linea: dict[str, set[str]] = {}
                    for a in choque:
                        for nombre, ts in solape[a].items():
                            por_linea.setdefault(nombre, set()).update(ts)
                    if len(por_linea) > 1:
                        motivo = "solapa en líneas abiertas " + ", ".join(sorted(por_linea))
                    else:
                        nombre = next(iter(por_linea))
                        espera = sorted(por_linea[nombre] - integrados[nombre])
                        if espera:
                            motivo = f"espera a {espera[0]} en la línea {nombre}"
                        elif _linea_llena(root, nombre):
                            motivo = f"línea {nombre} llena"
                        else:
                            # El archivo decide la línea: se encola en ella aunque
                            # la fila diga otro PM.
                            pm = duenos.get(nombre) or pm
                            linea = nombre
                elif not archivos:
                    motivo = "sin archivos declarados"
        resultado.append({"ticket": t, "pm": pm, "files": sorted(archivos),
                          "motivo": motivo, "linea": linea,
                          "alertas": _alertas_margen(repo, topes, archivos)})
    return resultado


def lanzables(gestion: str) -> list[dict]:
    """Única lista: evalúa sin cupo y aplica el cupo como último filtro."""
    from wake_nucleo import MAX_GLOBAL, puede_lanzar  # perezoso: el tope vive en el núcleo
    puede, razon = puede_lanzar(gestion, tope=MAX_GLOBAL)
    motivo = None if puede else ("sin cupo" if razon.startswith("sin cupo") else razon)
    resultado = _evaluar_sin_cupo(gestion)
    if motivo is not None:
        for fila in resultado:
            if fila["motivo"] is None:
                fila["motivo"] = motivo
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

    El pm y el ticket salen del lanzamiento en `.lanzar/log` (unica fuente).
    """
    from dw.nucleo import FINAL, launch_records, recibos as leer_recibos
    from inbox import _linea_activa
    registros = {e.get("id"): e for e in launch_records(root)}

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
