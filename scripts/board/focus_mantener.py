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
import shutil
import unicodedata

from focus import (
    DID,
    DATE,
    END_OF_ANCHOR,
    MAX_MAPA,
    anchor_lines,
    decisiones_dir_for,
    decision_header,
    directives,
    estados_tablero,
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
            import inbox  # perezoso: inbox no importa focus, no hay ciclo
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

# FOCO-CADUCA: vencimiento declarado por fila. La columna es opcional: una tabla
# sin ella se lee como DURABLE, igual que pasaba sin Supersedes.
CADUCA = "Caduca"
DURABLE = "—"
TICKET_SCOPE = re.compile(r"^[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+$")
NOCHE = re.compile(r"noche\s+(\d{1,2})\s*(?:->|→|a)\s*(\d{1,2})", re.IGNORECASE)
FRASIS_HOY = ("esta noche", "hoy")
FRASIS_MAÑANA = ("mañana", "manana")


def hoy_chile() -> datetime.date:
    try:
        from zoneinfo import ZoneInfo
        return datetime.datetime.now(ZoneInfo("America/Santiago")).date()
    except Exception:
        return datetime.date.today()


def _sin_tildes(texto: str) -> str:
    """Normaliza Scope para comparar: minúsculas y sin tildes."""
    return "".join(c for c in unicodedata.normalize("NFKD", texto or "")
                   if not unicodedata.combining(c)).lower()


def caduca_para(scope: str, palabras: str, hoy: datetime.date | None = None) -> str:
    """Deduce Caduca con la regla 3; nunca edita la cita y si no puede, escribe —."""
    hoy = hoy or hoy_chile()
    cita = _sin_tildes(palabras)
    if any(frase in cita for frase in FRASIS_HOY):
        return f"fecha:{hoy.isoformat()}"
    if any(frase in cita for frase in FRASIS_MAÑANA):
        return f"fecha:{(hoy + datetime.timedelta(days=1)).isoformat()}"
    noche = NOCHE.search(cita)
    if noche:
        dia, siguiente = int(noche[1]), int(noche[2])
        mes, anio = hoy.month, hoy.year
        if siguiente < dia:
            mes += 1
            if mes > 12:
                mes, anio = 1, anio + 1
        try:
            return f"fecha:{datetime.date(anio, mes, siguiente).isoformat()}"
        except ValueError:
            return DURABLE
    if TICKET_SCOPE.fullmatch((scope or "").strip()):
        return f"ticket:{scope.strip()}"
    return DURABLE


def _estados_pr(root: str) -> dict[str, str]:
    """Estado de las PR del registro local; sin registro no hay veredicto."""
    gd = os.path.dirname(os.path.abspath(focus_dir(root)))
    salida: dict[str, str] = {}
    for path in sorted(glob.glob(os.path.join(gd, "inbox", ".lineas", "*.json"))):
        try:
            with open(path, encoding="utf-8") as fh:
                dato = json.load(fh)
        except (OSError, ValueError):
            continue
        if isinstance(dato, dict):
            num = dato.get("pr") or dato.get("pr_numero")
            if num is not None and dato.get("status"):
                salida[str(num)] = str(dato["status"])
    return salida


def _cumplida(caduca: str, hoy: datetime.date, estados: dict[str, str],
              prs: dict[str, str]) -> bool | None:
    """True si ya venció, False si sigue, None si no se pudo leer (fail-closed)."""
    valor = (caduca or DURABLE).strip()
    if valor in ("", "-", DURABLE):
        return False
    if valor.startswith("ticket:"):
        estado = estados.get(valor.split(":", 1)[1].strip())
        if estado is None:
            return None
        return estado.strip().lower().startswith(("closed", "dropped"))
    if valor.startswith("pr:"):
        estado = prs.get(valor.split(":", 1)[1].strip())
        if estado is None:
            return None
        return estado.strip().lower().startswith(("merged", "closed"))
    if valor.startswith("fecha:"):
        try:
            return datetime.date.fromisoformat(valor.split(":", 1)[1].strip()) < hoy
        except ValueError:
            return None
    return None


def _poner_celda(linea: str, columnas: list[str] | None, nombre: str, valor: str) -> str:
    """Cambia solo una celda por cabecera, como `_renombrar_id` hace con Id."""
    partes = linea.split("|")
    if not columnas or nombre not in columnas or len(partes) - 2 != len(columnas):
        return linea
    partes[columnas.index(nombre) + 1] = f" {valor} "
    return "|".join(partes)


def _agregar_celda(linea: str, valor: str) -> str:
    texto = linea.rstrip()
    if not texto.endswith("|"):
        return linea
    if set(texto.replace("|", "").strip()) <= set("-:"):  # fila separadora
        return texto + f"{valor}|"
    return texto[:-1].rstrip() + f" | {valor} |"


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


def _mover_filas(texto: str, estados: dict[str, str], notas: list[str], *,
                 hoy: datetime.date, estados_ticket: dict[str, str],
                 prs: dict[str, str]) -> tuple[str, list[str]]:
    """Mueve al final de ## Archived lo vencido y lo no vigente, sin tocar la cita."""
    lines = texto.splitlines()
    inicio = next((i for i, l in enumerate(lines) if END_OF_ANCHOR.match(l)), len(lines))
    columnas, mover, vencidas = None, [], {}
    for i in range(inicio):
        if not lines[i].startswith("|"):
            continue
        if _columnas(lines[i]):
            columnas = _columnas(lines[i])
            continue
        c = _celdas(lines[i])
        if not c or not re.fullmatch(DID, c[0]):
            continue
        caduca = (c[columnas.index(CADUCA)]
                  if columnas and CADUCA in columnas and len(c) == len(columnas) else DURABLE)
        if _cumplida(caduca, hoy, estados_ticket, prs) is True:
            mover.append(i)
            vencidas[i] = caduca
            continue
        estado = _estado_fila(lines[i], columnas)
        relevo = re.match(rf"superseded by ({DID})", estado)
        if estado == "in force" or (relevo and estados.get(relevo.group(1)) != "in force"):
            continue
        mover.append(i)
    if not (mover or notas):
        return texto, []
    quedan = [l for i, l in enumerate(lines[:inicio]) if i not in mover]
    movidas = [_poner_celda(lines[i], columnas, "Status",
                            f"expired ({vencidas[i]}, {hoy.isoformat()})")
               if i in vencidas else lines[i] for i in mover]
    tabla = ("| " + " | ".join(columnas) + " |") if columnas else \
        "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |"
    sep = "|" + "|".join("-" * 3 for _ in _celdas(tabla)) + "|"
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
    elif columnas and CADUCA in columnas:
        for i in range(inicio_arch, fin):
            if _columnas(resto[i]) and CADUCA not in _columnas(resto[i]):
                resto[i] = _agregar_celda(resto[i], CADUCA)
                if i + 1 < fin:
                    resto[i + 1] = _agregar_celda(resto[i + 1], "---")
                break
    vistos = {_celdas(l)[0] for l in resto[inicio_arch:fin]
              if _celdas(l) and re.fullmatch(DID, _celdas(l)[0])}
    nuevas = [l for l in movidas if _celdas(l)[0] not in vistos]
    resto[fin:fin] = nuevas + [n for n in notas if n not in texto]
    return "\n".join(quedan + resto) + "\n", nuevas


def archivar(root: str, *, dry: bool = False, hoy: datetime.date | None = None,
             estados_ticket: dict[str, str] | None = None,
             prs: dict[str, str] | None = None) -> list[str]:
    """Mueve a ## Archived lo vencido o no vigente y renumera ids repetidos.

    Solo mueve filas y cambia la celda Id del duplicado más nuevo y el Status de
    las vencidas; nunca toca "Human's words". Sin STATUS o sin PR legible, la
    fila se queda donde está. Idempotente: una segunda pasada no escribe.
    """
    por_id, estados = _indexar(root)
    hoy = hoy or hoy_chile()
    if estados_ticket is None:
        try:
            estados_ticket = estados_tablero(root)
        except Exception:
            estados_ticket = {}  # STATUS ilegible: fail-closed, nada se mueve
    if prs is None:
        try:
            prs = _estados_pr(root)
        except Exception:
            prs = {}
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
        texto, movidas = _mover_filas("\n".join(lines) + "\n", estados, notas,
                                      hoy=hoy, estados_ticket=estados_ticket, prs=prs)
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


def mismos_alcances(texto: str) -> list[str]:
    """FOCO-CADUCA 4: un aviso por par con el mismo Scope normalizado; no reemplaza."""
    filas: list[tuple[str, str, str]] = []
    columnas = None
    for linea in anchor_lines(texto):
        if not linea.startswith("|"):
            continue
        if _columnas(linea):
            columnas = _columnas(linea)
            continue
        c = _celdas(linea)
        if not c or not re.fullmatch(DID, c[0]):
            continue
        def celda(nombre, indice):
            if columnas and nombre in columnas and len(c) == len(columnas):
                return c[columnas.index(nombre)]
            return c[indice] if len(c) > indice else ""
        if celda("Kind", 1) not in ("decision", "constraint"):
            continue
        filas.append((c[0], _sin_tildes(celda("Scope", 2)), celda("Date", 4)))
    avisos = []
    for i, uno in enumerate(filas):
        for otro in filas[i + 1:]:
            if uno[0] == otro[0] or uno[1] != otro[1]:
                continue
            viejo, nuevo = sorted((uno, otro), key=lambda x: (x[2], x[0]))
            avisos.append(f"{viejo[0]} y {nuevo[0]} rigen el mismo alcance: "
                          f"¿{nuevo[0]} reemplaza a {viejo[0]}?")
    return avisos


def durables_inactivas(root: str, today: datetime.date | None = None,
                       dias: int = 14, estados: dict[str, str] | None = None) -> list[str]:
    """FOCO-CADUCA 5: un aviso semanal, sin archivar nada por su cuenta."""
    today = today or hoy_chile()
    if estados is None:
        try:
            estados = estados_tablero(root)
        except Exception:
            estados = {}
    activos = {_sin_tildes(t) for t, e in estados.items()
               if e.strip().lower().startswith(("in progress", "reported"))}
    recientes: set[str] = set()
    dd = decisiones_dir_for(root)
    if dd is not None:
        for path in sorted(glob.glob(os.path.join(dd, "*.md"))):
            texto = read(path) or ""
            fecha = (decision_header(texto, "fecha") or "")[:10]
            if DATE.match(fecha) and (today - datetime.date.fromisoformat(fecha)).days <= dias:
                recientes.update(_sin_tildes(t) for t in
                                 re.findall(r"[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+", texto))
    durables: list[str] = []
    for f in _archivos_foco(root):
        columnas = None
        for linea in anchor_lines(read(f) or ""):
            if not linea.startswith("|"):
                continue
            if _columnas(linea):
                columnas = _columnas(linea)
                continue
            c = _celdas(linea)
            if not c or not re.fullmatch(DID, c[0]):
                continue
            def celda(nombre, indice):
                if columnas and nombre in columnas and len(c) == len(columnas):
                    return c[columnas.index(nombre)]
                return c[indice] if len(c) > indice else ""
            if celda(CADUCA, 7).strip() not in ("", "-", DURABLE):
                continue
            fecha = celda("Date", 4)
            if not DATE.match(fecha) or (today - datetime.date.fromisoformat(fecha)).days <= dias:
                continue
            scope = celda("Scope", 2)
            if _sin_tildes(scope) in activos or _sin_tildes(scope) in recientes:
                continue
            durables.append(f"{c[0]} ({scope})")
    if not durables:
        return []
    return [f"aviso semanal: {len(durables)} durables sin cambios en {dias} días, "
            "¿sigue vigente? " + ", ".join(durables)]


def migrar_caduca(root: str, *, hoy: datetime.date | None = None,
                  respaldo: str | None = None, dry: bool = False) -> list[str]:
    """FOCO-CADUCA 6: única, con respaldo; llena Caduca con la regla 3 o —."""
    hoy = hoy or hoy_chile()
    foco = focus_dir(root)
    destino = respaldo or os.path.join(os.path.dirname(os.path.abspath(foco)),
                                       ".caduca-respaldo-" + hoy.isoformat())
    cambios = []
    for f in _archivos_foco(root):
        original = read(f)
        if original is None:
            continue
        lines, salida = original.splitlines(), []
        columnas, agregar, i = None, False, 0
        while i < len(lines):
            linea = lines[i]
            if _columnas(linea):
                columnas = _columnas(linea)
                agregar = CADUCA not in columnas
                salida.append(_agregar_celda(linea, CADUCA) if agregar else linea)
                i += 1
                continue
            if linea.startswith("|"):
                c = _celdas(linea)
                if agregar and c and set("".join(c).strip()) <= set("-:"):
                    salida.append(_agregar_celda(linea, "---"))  # separador, esté donde esté
                    i += 1
                    continue
                if columnas and len(c) == len(columnas) and re.fullmatch(DID, c[0]):
                    def celda(nombre, indice):
                        return c[columnas.index(nombre)] if nombre in columnas else \
                            (c[indice] if len(c) > indice else "")
                    valor = (celda(CADUCA, 7).strip() if not agregar else None)
                    if agregar or valor in ("", "-"):
                        vigente = celda("Status", 6).strip().lower().startswith("in force")
                        deduce = (caduca_para(celda("Scope", 2),
                                              celda("Human's words", 3), hoy)
                                  if vigente else DURABLE)
                        if agregar:
                            salida.append(_agregar_celda(linea, deduce))
                        else:
                            partes = linea.split("|")
                            partes[columnas.index(CADUCA) + 1] = f" {deduce} "
                            salida.append("|".join(partes))
                        i += 1
                        continue
            salida.append(linea)
            i += 1
        nuevo = "\n".join(salida) + "\n"
        if nuevo == original:
            continue
        if not dry:
            destino_f = os.path.join(destino, os.path.relpath(f, foco))
            os.makedirs(os.path.dirname(destino_f), exist_ok=True)
            shutil.copy2(f, destino_f)
            with open(f, "w", encoding="utf-8") as fh:
                fh.write(nuevo)
        cambios.append(f"{os.path.relpath(f, foco)}: Caduca migrada (respaldo en {destino})")
    return cambios


def add(path: str, ident: str, kind: str, scope: str, palabras: str,
        fecha: str = "", sup: str = DURABLE, status: str = "in force",
        *, hoy: datetime.date | None = None) -> str:
    """Agrega una fila con Caduca deducida; la cita `palabras` nunca se edita."""
    hoy = hoy or hoy_chile()
    caduca = caduca_para(scope, palabras, hoy)
    fila = (f"| {ident} | {kind} | {scope} | {palabras} | "
            f"{fecha or hoy.isoformat()} | {sup} | {status} | {caduca} |")
    texto = read(path)
    if texto is None:
        texto = ("# Focus\n\n**Level:** line\n**State:** active\n\n## Directives in force\n\n"
                 "| Id | Kind | Scope | Human's words | Date | Supersedes | Status | Caduca |\n"
                 "|---|---|---|---|---|---|---|---|\n")
    lines = texto.splitlines()
    cab = next((i for i, l in enumerate(lines) if _columnas(l)), None)
    if cab is None:
        lines += ["", "| Id | Kind | Scope | Human's words | Date | Supersedes | Status | Caduca |",
                  "|---|---|---|---|---|---|---|---|", fila]
    else:
        columnas = _columnas(lines[cab])
        fin = cab + 2
        if CADUCA not in columnas:
            lines[cab] = _agregar_celda(lines[cab], CADUCA)
            if cab + 1 < len(lines):
                lines[cab + 1] = _agregar_celda(lines[cab + 1], "---")
            while fin < len(lines) and lines[fin].startswith("|"):
                lines[fin] = _agregar_celda(lines[fin], DURABLE)
                fin += 1
        else:
            while fin < len(lines) and lines[fin].startswith("|"):
                fin += 1
        lines.insert(fin, fila)
    with open(path, "w", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")
    return fila


COMANDOS = {"add", "migrar-caduca"}


def subcomandos(sub) -> None:
    a = sub.add_parser("add", help="agrega una fila y deduce Caduca sin editar la cita")
    a.add_argument("file", help="archivo focus donde agregar la fila")
    a.add_argument("--id", required=True)
    a.add_argument("--kind", default="nuance")
    a.add_argument("--scope", required=True)
    a.add_argument("--palabras", required=True)
    a.add_argument("--date", default="")
    a.add_argument("--sup", default=DURABLE)
    m = sub.add_parser("migrar-caduca", help="migración única con respaldo")
    m.add_argument("path", help="carpeta focus")
    m.add_argument("--respaldo")
    m.add_argument("--dry-run", action="store_true")


def ejecutar(args) -> int:
    if args.cmd == "add":
        print(add(args.file, args.id, args.kind, args.scope, args.palabras,
                  args.date, args.sup))
        return 0
    for cambio in migrar_caduca(args.path, respaldo=args.respaldo, dry=args.dry_run):
        print(cambio)
    return 0
