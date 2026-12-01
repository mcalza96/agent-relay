#!/usr/bin/env python3
"""Mantenimiento mecánico del ancla: archivar, decisiones sin fila y mapa.

FOCO-COHERENTE R2: lo que `focus.py` y el barrido no deben cargar en su spans.
Mueve filas y calcula el mapa al imprimir; nunca resume ni edita las palabras
del dueño. `focus` importa este módulo de forma perezosa para evitar el ciclo.
"""
from __future__ import annotations

import datetime
import glob
import json
import os
import re

from board.focus import (
    DID,
    DATE,
    END_OF_ANCHOR,
    MAX_MAPA,
    decisiones_dir_for,
    decision_header,
    directives,
    focus_dir,
    header,
    read,
    state,
    status,
    status_dir_for,
)


def mapa_lineas(root: str) -> str:
    """Línea → PM → estado → tickets activos → PR; se calcula al imprimir, nunca se guarda."""
    foco = focus_dir(root)
    if not os.path.isdir(foco):
        return ""
    filas = []
    for f in sorted(glob.glob(os.path.join(foco, "lines", "*.md"))):
        t, n = read(f) or "", os.path.basename(f)[:-3]
        filas.append([n, header(t, "PM") or n, state(t) or "sin estado", "", "—"])
    if not filas:
        return ""

    def poner(linea, campo, valor):
        for fila in filas:
            if fila[0] == linea or fila[1] == linea or fila[1].endswith("-" + linea):
                actual = fila[campo]
                if actual in ("", "—"):
                    fila[campo] = valor
                else:
                    fila[campo] = f"{actual} {valor}".strip()
                return

    gd = status_dir_for(root) or os.path.dirname(os.path.abspath(foco))
    if status is not None:
        try:
            for _r, _n, c in status.filas(gd):  # la celda escrita, no la derivada
                m = re.match(r"[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*", c[0].strip())
                if m and c[3].strip().startswith(("in progress", "reported")):
                    poner(c[1].strip().split("/")[-1], 3, m.group(0))
        except Exception:
            pass  # un STATUS roto no impide entregar el ancla
    try:
        for path in glob.glob(os.path.join(gd, "inbox", ".lineas", "*.json")):
            with open(path, encoding="utf-8") as fh:
                d = json.load(fh)
            if isinstance(d, dict) and d.get("status") == "open" and (
                    d.get("pr") or d.get("pr_numero")):
                poner(d.get("linea") or "", 4, f"#{d.get('pr') or d.get('pr_numero')}")
    except (OSError, ValueError):
        pass
    sobran = max(0, len(filas) - (MAX_MAPA - 3))
    tope = MAX_MAPA - 2 - (1 if sobran else 0)
    salida = ["| Línea | PM | Estado | Tickets activos | PR |", "|---|---|---|---|---|"]
    salida += ["| " + " | ".join(f) + " |" for f in filas[:tope]]
    if sobran:
        salida.append(f"| +{sobran} | … | | | |")
    return "Mapa de líneas (generado al imprimir, no guardado):\n\n" + "\n".join(salida)


DECISION_DUENO_RE = re.compile(r"\[decisi[oó]n-due[ñn]o\]", re.IGNORECASE)


def decisiones_sin_fila(root: str, today: datetime.date | None = None) -> list[str]:
    """[decisión-dueño] del buzón y decisiones/*.md vigentes sin fila que los cite."""
    foco = focus_dir(root) if os.path.isdir(root) else os.path.dirname(os.path.abspath(root))
    archivos: list[str] = []
    if os.path.isfile(os.path.join(foco, "PROJECT.md")):
        archivos.append(os.path.join(foco, "PROJECT.md"))
    archivos += sorted(glob.glob(os.path.join(foco, "lines", "*.md")))
    fechas = [d.date for f in archivos for d in directives((read(f) or "").splitlines())
              if DATE.match(d.date)]
    if not fechas:
        return []
    ultima, citado = max(fechas), "\n".join(read(f) or "" for f in archivos)
    faltan: list[str] = []
    buzon = os.path.join(os.path.dirname(os.path.abspath(foco)), "inbox")
    if os.path.isdir(buzon):
        try:
            import messaging.mailbox as inbox  # perezoso: inbox no importa focus, no hay ciclo
            for pm in inbox.mailboxes(buzon):
                for msg in inbox.messages(buzon, pm):
                    fecha, mid = (msg.sent or "")[:10], re.search(r"\bM-\d+\b", msg.text)
                    if (not DECISION_DUENO_RE.search(msg.text or "")
                            or not DATE.match(fecha)
                            or fecha <= ultima
                            or (mid and mid.group(0) in citado)
                            or (not mid and msg.text in citado)):
                        continue
                    ident = mid.group(0) if mid else msg.id
                    faltan.append(f"{pm}.md: [decisión-dueño] {ident} ({fecha}) sin fila que lo cite")
        except Exception:
            pass  # un buzón ilegible nunca tumba el check
    dd = decisiones_dir_for(root)
    if dd is not None:
        for f in sorted(glob.glob(os.path.join(dd, "*.md"))):
            t, stem = read(f) or "", os.path.basename(f)[:-3]
            if (decision_header(t, "estado") or "").strip() != "vigente":
                continue
            fecha = (decision_header(t, "fecha") or "")[:10]
            if not DATE.match(fecha):
                fecha = (re.search(r"\d{4}-\d{2}-\d{2}", stem) or [""])[0]
            mid = re.search(r"\bM-\d+\b", t)
            if not fecha or fecha <= ultima or stem in citado or (mid and mid.group(0) in citado):
                continue
            faltan.append(f"{stem}.md ({fecha}) sin fila que lo cite")
    return faltan


# ARCHIVAR-MECANICO: mover y renumerar, nunca resumir ni editar las palabras del dueño.
NOTA_ARCHIVAR = "<!-- FOCO-ARCHIVAR:"


def _celdas(linea: str) -> list[str]:
    return [c.strip() for c in linea.strip().strip("|").split("|")]


def _columnas(linea: str) -> list[str] | None:
    c = _celdas(linea)
    return c if c and c[0] == "Id" else None


def _archivos_foco(root: str) -> list[str]:
    d = focus_dir(root)
    if os.path.isfile(os.path.join(d, "PROJECT.md")):
        return [os.path.join(d, "PROJECT.md")] + sorted(glob.glob(os.path.join(d, "lines", "*.md")))
    return sorted(glob.glob(os.path.join(d, "lines", "*.md")))


def _estado_fila(linea: str, columnas: list[str] | None) -> str:
    c = _celdas(linea)
    if columnas and "Status" in columnas and len(c) == len(columnas):
        return c[columnas.index("Status")]
    return c[-1] if c else ""


def _indexar(root: str) -> tuple[dict, dict]:
    """{id: [(archivo, n, fecha, status)]} y {id: status} de todo el foco."""
    por_id: dict[str, list[tuple]] = {}
    estados: dict[str, str] = {}
    for f in _archivos_foco(root):
        columnas = None
        for n, linea in enumerate((read(f) or "").splitlines()):
            if not linea.startswith("|"):
                continue
            if _columnas(linea):
                columnas = _columnas(linea)
                continue
            c = _celdas(linea)
            if not c or not re.fullmatch(DID, c[0]):
                continue
            if columnas and "Date" in columnas and len(c) == len(columnas):
                fecha = c[columnas.index("Date")]
            else:
                fecha = c[-2]
            estados[c[0]] = _estado_fila(linea, columnas)
            por_id.setdefault(c[0], []).append((f, n, fecha, estados[c[0]]))
    return por_id, estados


def _renombrar_id(linea: str, columnas: list[str] | None, nuevo: str) -> str:
    """Cambia solo la celda Id: ni un espacio ni una palabra del dueño se tocan."""
    partes = linea.split("|") if linea.startswith("|") else []
    if not columnas or "Id" not in columnas or len(partes) - 2 != len(columnas):
        return linea
    i = columnas.index("Id") + 1
    viejo = partes[i].strip()
    if not re.fullmatch(DID, viejo):
        return linea
    partes[i] = partes[i].replace(viejo, nuevo, 1)
    return "|".join(partes)


def _mover_filas(texto: str, estados: dict[str, str], notas: list[str]) -> tuple[str, list[str]]:
    """Mueve las filas no vigentes al final de ## Archived, sin editarlas."""
    lines = texto.splitlines()
    inicio = next((i for i, l in enumerate(lines) if END_OF_ANCHOR.match(l)), len(lines))
    columnas, mover = None, []
    for i in range(inicio):
        if not lines[i].startswith("|"):
            continue
        if _columnas(lines[i]):
            columnas = _columnas(lines[i])
            continue
        c = _celdas(lines[i])
        if not c or not re.fullmatch(DID, c[0]):
            continue
        estado = _estado_fila(lines[i], columnas)
        relevo = re.match(rf"superseded by ({DID})", estado)
        if estado == "in force" or (relevo and estados.get(relevo.group(1)) != "in force"):
            continue
        mover.append(i)
    if not (mover or notas):
        return texto, []
    quedan = [l for i, l in enumerate(lines[:inicio]) if i not in mover]
    movidas = [lines[i] for i in mover]
    tabla = "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |"
    sep = "|---|---|---|---|---|---|---|"
    if inicio == len(lines):
        resto = ["", "## Archived", "", tabla, sep]
    elif END_OF_ANCHOR.match(lines[inicio]).group(1).lower() == "archived":
        resto = lines[inicio:]
    else:
        resto = ["", "## Archived", "", tabla, sep] + lines[inicio:]
    inicio_arch = next(i for i, l in enumerate(resto) if l.strip() == "## Archived")
    fin = next((i for i in range(inicio_arch + 1, len(resto)) if resto[i].startswith("## ")), len(resto))
    if not any(_columnas(l) for l in resto[inicio_arch:fin]):
        resto[fin:fin] = ["", tabla, sep]
        fin += 3
    vistos = {_celdas(l)[0] for l in resto[inicio_arch:fin]
              if _celdas(l) and re.fullmatch(DID, _celdas(l)[0])}
    nuevas = [l for l in movidas if _celdas(l)[0] not in vistos]
    resto[fin:fin] = nuevas + [n for n in notas if n not in texto]
    return "\n".join(quedan + resto) + "\n", nuevas


def archivar(root: str, *, dry: bool = False) -> list[str]:
    """Mueve a ## Archived lo que no está in force y renumera ids repetidos.

    Solo mueve filas (byte a byte) y cambia la celda Id del duplicado más nuevo;
    nunca toca "Human's words". Las líneas closed/discarded se trasladan a
    lines/archivadas/. Idempotente: una segunda pasada no escribe.
    """
    por_id, estados = _indexar(root)
    renombrados: dict[tuple[str, int], tuple[str, str]] = {}
    usados = set(por_id)
    siguiente = max((int(m.group(1)) for i in por_id if (m := re.match(r"D-(\d+)", i))), default=0)
    for ident, filas in sorted(por_id.items()):
        if len(filas) < 2:
            continue
        ordenadas = sorted(filas, key=lambda x: (x[2], x[0], x[1]))
        for f, n, _fecha, _estado in ordenadas[1:]:  # conserva el más antiguo
            while f"D-{siguiente}" in usados:
                siguiente += 1
            nuevo = f"D-{siguiente}"
            usados.add(nuevo)
            renombrados[(f, n)] = (ident, nuevo)
            siguiente += 1
    cambios: list[str] = []
    for f in _archivos_foco(root):
        original = read(f)
        if original is None:
            continue
        lines = original.splitlines()
        columnas, cuantos = None, 0
        for i, linea in enumerate(lines):
            if _columnas(linea):
                columnas = _columnas(linea)
            if (f, i) in renombrados:
                lines[i] = _renombrar_id(linea, columnas, renombrados[(f, i)][1])
                cuantos += 1
        notas = [f"{NOTA_ARCHIVAR} {v} → {n} -->"
                 for (archivo, _i), (v, n) in renombrados.items() if archivo == f]
        texto, movidas = _mover_filas("\n".join(lines) + "\n", estados, notas)
        if texto != original:
            if not dry:
                with open(f, "w", encoding="utf-8") as fh:
                    fh.write(texto)
            rel = os.path.relpath(f, focus_dir(root))
            if movidas:
                cambios.append(f"{rel}: {len(movidas)} líneas a ## Archived")
            if cuantos:
                cambios.append(f"{rel}: {cuantos} ids renumerados")
    lines_dir = os.path.join(focus_dir(root), "lines")
    destino = os.path.join(lines_dir, "archivadas")
    for f in sorted(glob.glob(os.path.join(lines_dir, "*.md"))):
        t = read(f) or ""
        st = (state(t) or "").strip().lower()
        if not (st.startswith("closed") or "discarded" in st):
            continue
        d = os.path.join(destino, os.path.basename(f))
        if os.path.exists(d):
            if read(d) == t and not dry:
                os.remove(f)
                cambios.append(f"lines/{os.path.basename(f)} → lines/archivadas/")
            continue
        if not dry:
            os.makedirs(destino, exist_ok=True)
            os.replace(f, d)
        cambios.append(f"lines/{os.path.basename(f)} → lines/archivadas/")
    return cambios
