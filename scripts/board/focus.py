#!/usr/bin/env python3
"""Print, check and archive PM focus files (references/focus-log.md).

    focus.py anchor focus/ [--line ui]   the anchors a PM must hold
    focus.py hook focus/ < event.json    SessionStart alias to `relay ancla`
    focus.py check focus/                flag what lets an objective drift
    focus.py archivar focus/ [--dry-run] move non-in-force rows, renumber duplicate ids
    focus.py claim SIM --by PM-ui        next free id, never handed out twice

PROJECT.md is the PO's anchor; lines/<line>.md is one PM's mandate; EPIC.md holds epic goals.
An anchor is everything above "## Archived" (or legacy "## Log"). Formatting lives in `relay
ancla`, single entry; problems are "[focus]" warnings with exit 0, so hooks never block.
`check` flags bad Level/State, size, row length, repeated ids, bad statuses, stale cites,
zero/several objectives, stale lines, the decisiones/ tree and ticket class fields; live
conditions and plan advance print as AVISO. Exit: 0 clean, 1 flagged, 2 usage.
"""
from __future__ import annotations

from core import main as refmain
import argparse
import datetime
import glob
import json
import os
import re
import roles
import sys
from dataclasses import dataclass

try:
    import gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore

try:
    import status  # type: ignore
except ImportError:
    status = None  # type: ignore

KINDS = {"objective", "constraint", "nuance", "decision"}
END_OF_ANCHOR = re.compile(r"^##\s+(Archived|Log)\s*$")
DID = r"D-[A-Z]*\d+"
SUPERSEDED = re.compile(rf"superseded by ({DID})")
STATUS_OK = re.compile(rf"^(in force\b|(superseded|suspended) by {DID}|executed \(.+\))")
MAX_ROW_CHARS = 1500
STATE_OK = re.compile(r"^(active|paused|closed \(\d{4}-\d{2}-\d{2}\))$")
LEVELS = {"project", "line"}
DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")


@dataclass
class Directive:
    id: str
    kind: str
    date: str
    status: str
    line: int
    supersedes: str | None = None  # None: the table has no Supersedes column


def anchor_lines(text: str) -> list[str]:
    """The anchor: every line above "## Archived" (or a legacy "## Log")."""
    lines = text.splitlines()
    end = next((i for i, l in enumerate(lines) if END_OF_ANCHOR.match(l)), len(lines))
    return lines[:end]


def header(text: str, name: str) -> str | None:
    """Value of a "**Name:** value" line, or None."""
    m = re.search(rf"^\*\*{name}:\*\*\s*(.*?)\s*$", text, re.M)
    return m.group(1) if m else None


def state(text: str) -> str | None:
    return header(text, "State")


def read(path: str) -> str | None:
    try:
        with open(path, encoding="utf-8") as f:
            return f.read()
    except OSError:
        return None


def anchor_text(path: str, text: str) -> str:
    return f"<!-- {path} -->\n" + "\n".join(anchor_lines(text)).rstrip()


def focus_dir(path: str) -> str:
    """La carpeta focus que corresponde a path. Si path no tiene PROJECT.md, sube hasta el
    .scrum.toml del proyecto y usa <gestión>/focus. 2026-11-17: los hooks de Claude pasaban
    $CLAUDE_PROJECT_DIR (portafolio) o $CLAUDE_PROJECT_DIR/focus (costos) y ninguno tenía
    PROJECT.md: el objetivo vive en la carpeta de gestión, y ninguna sesión lo recibía."""
    if os.path.isfile(os.path.join(path, "PROJECT.md")) or gestion is None:
        return path
    repo = os.path.abspath(path)
    while not os.path.isfile(os.path.join(repo, ".scrum.toml")):
        if os.path.dirname(repo) == repo:
            return path
        repo = os.path.dirname(repo)
    found = os.path.join(gestion.raiz_gestion(repo), "focus")
    return found if os.path.isdir(found) else path


def pm_lines(root: str, pm: str) -> list[str]:
    """Las líneas de un buzón según el registro de `focus/lines`: las que declaran
    `**PM:** pm`; si ninguna, la que se llama como pm tras el guion del rol
    (dueño, 2026-11-17). El prefijo del buzón no decide la identidad."""
    declared, by_name = [], []
    for f in sorted(glob.glob(os.path.join(focus_dir(root), "lines", "*.md"))):
        name = os.path.basename(f)[:-3]
        m = re.search(r"^\*\*PM:\*\*\s*([\w.-]+)", read(f) or "", re.M)
        if m and m.group(1) == pm:
            declared.append(name)
        elif not m and (pm == name or pm.endswith("-" + name)):
            by_name.append(name)
    return declared or by_name


def anchor_pm(root: str, pm: str) -> str:
    """Anclas del buzón: proyecto para el PO (más mapa), proyecto y líneas para un PM."""
    es_po = pm == roles.po(root)
    lines = [] if es_po else pm_lines(root, pm)
    if not lines:
        out = anchor(root)
        if es_po and (mapa := mapa_lineas(root)):
            out += "\n\n" + mapa
        else:
            out = (f"[focus] {pm} no tiene línea: agrega `**PM:** {pm}` a su archivo en "
                   "focus/lines/ o pide al PO que la cree.\n\n" + out)
        return out
    return anchor(root, lines)


MAX_MAPA = 40  # MAPA-PARA-PO: tope de líneas de la tabla, calculada al imprimir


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
                fila[campo] = f"{actual} {valor}".strip() if actual not in ("", "—") else valor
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
            if isinstance(d, dict) and d.get("status") == "open" and (d.get("pr") or d.get("pr_numero")):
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


def anchor(root: str, line: str | list[str] | None = None) -> str:
    """Anchors a PM of `line` must hold: the project, and the line(s) if given.

    root is a folder with PROJECT.md and lines/*.md, or a single focus file. Never raises: problems
    come back as "[focus]" warnings, so a hook never blocks a session.
    """
    if not os.path.isdir(root):
        text = read(root)
        if text is None:
            return f"[focus] {root} not found. Ask the PO for the objective before any ticket."
        return anchor_text(root, text)
    root = focus_dir(root)
    warn, parts = [], []
    project = os.path.join(root, "PROJECT.md")
    text = read(project)
    if text is None:
        warn.append(f"no {project}: the project objective is not written down. Ask the PO for it.")
    else:
        parts.append(anchor_text(project, text))
    for line in ([line] if isinstance(line, str) else line or []):
        f = os.path.join(root, "lines", f"{line}.md")
        t = read(f)
        if t is None:
            warn.append(f"no {f}: line {line!r} has no focus yet. Copy templates/FOCUS.md there "
                        "and write the PO's words as D-1.")
        else:
            if state(t) != "active":
                warn.append(f"line {line!r} is {state(t) or 'without state'}, not active.")
            parts.append(anchor_text(f, t))
    return "\n\n".join([f"[focus] {w}" for w in warn] + parts)


FOCO_MARK = "Ancla de foco"


def con_foco(root: str, buzon: str, texto: str, *, pendiente: bool,
             linea: str | None = None) -> str:
    """Anteponer el ancla del turno al aviso de un wake.

    FOCO-UNA-ENTRADA: el ancla la compone siempre `relay ancla`. Vive aquí porque
    los adapters ya importan este módulo (frontera R3) y no pueden importar el
    despertar; la decisión de cuándo hace falta la toma el adapter con su base.
    """
    if not pendiente:
        return texto
    try:
        import relay
        proyecto = os.path.dirname(os.path.abspath(root))
        foco = os.path.join(proyecto, "focus")
        proyecto = foco if os.path.isfile(os.path.join(foco, "PROJECT.md")) else proyecto
        with relay.identidad_turno(buzon, linea):
            ancla = relay.ancla_con_pendientes(proyecto).rstrip()
    except Exception:
        return texto  # el foco nunca impide despertar
    if not ancla:
        return texto
    return (f"{FOCO_MARK} de {buzon} (sesión nueva o recién compactada): léela entera antes de "
            f"actuar; manda sobre tu resumen de la conversación.\n\n{ancla}\n\n---\n\n{texto}")


def directives(lines: list[str]) -> list[Directive]:
    """Rows of the directives table: | Id | Kind | Scope | Human's words | Date | Supersedes | Status |.

    Columns are read by the table's header, so a table without Supersedes (the older format)
    still parses; rows under no matching header are read as Date and Status in the last two."""
    found, cols = [], None
    for n, line in enumerate(lines, 1):
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if cells and cells[0] == "Id":
            cols = cells
        elif len(cells) >= 6 and re.fullmatch(DID, cells[0]):
            if cols and len(cells) == len(cols) and "Date" in cols and "Status" in cols:
                row = dict(zip(cols, cells))
                found.append(Directive(cells[0], cells[1], row["Date"], row["Status"], n,
                                       row.get("Supersedes")))
            else:
                found.append(Directive(cells[0], cells[1], cells[-2], cells[-1], n))
    return found


SUPERSEDES_NONE = {"—", "-"}


def supersedes_flags(ds: list[Directive], every: dict[str, Directive]) -> list[str]:
    """A new directive says which ones it makes obsolete, or "—" after checking there are none,
    and each one it names is marked superseded by it: the check runs when the row is written,
    not when someone remembers to look."""
    flags = []
    for d in ds:
        if d.supersedes is None:
            continue
        v = d.supersedes.strip()
        if not v:
            flags.append(f"line {d.line}: {d.id} has an empty Supersedes: write the ids it makes "
                         "obsolete, or — after checking the directives in force")
            continue
        if v in SUPERSEDES_NONE:
            continue
        for old in re.split(r"[,\s]+", v):
            if not re.fullmatch(DID, old):
                flags.append(f"line {d.line}: {d.id} supersedes {old!r}: expected D-<n> ids or —")
            elif old not in every:
                flags.append(f"line {d.line}: {d.id} supersedes {old}, which does not exist")
            elif every[old].status != f"superseded by {d.id}":
                flags.append(f"line {d.line}: {d.id} supersedes {old}, which is still "
                             f"{every[old].status!r}: mark it superseded by {d.id} and move it "
                             "to ## Archived")
    return flags


def check(text: str, max_anchor_lines: int, max_anchor_bytes: int = 12000) -> list[str]:
    flags = []
    st = state(text)
    if st is None:
        flags.append('no "**State:**" line (active, paused, or closed (YYYY-MM-DD))')
    elif not STATE_OK.match(st):
        flags.append(f"state {st!r}: expected active, paused, or closed (YYYY-MM-DD)")
    level = header(text, "Level")
    if level == "epic":
        flags.append("level 'epic': the epic level is gone; its objective lives in the epic's "
                     "EPIC.md")
    elif level not in LEVELS:
        flags.append(f'level {level!r}: expected a "**Level:**" line with project or line')
    anchor = anchor_lines(text)
    if len(anchor) > max_anchor_lines:
        flags.append(f"anchor is {len(anchor)} lines (max {max_anchor_lines}): archive superseded "
                     "directives, or the work has too many open fronts (rule 7)")
    size = len("\n".join(anchor).encode())
    if size > max_anchor_bytes:
        flags.append(f"anchor is {size} bytes (max {max_anchor_bytes}): archive executed and "
                     "superseded directives; never summarize the human's words to fit")

    ds = directives(anchor)
    every = {d.id: d for d in directives(text.splitlines())}
    all_ids = set(every)
    if ds and all(d.supersedes is None for d in ds):
        flags.append("the directives table has no Supersedes column: add it before Status and "
                     "fill each row with the ids it makes obsolete, or — after checking")
    flags += supersedes_flags(ds, every)
    ids: dict[str, int] = {}
    for d in ds:
        if d.id in ids:
            flags.append(f"line {d.line}: {d.id} repeats (first at line {ids[d.id]})")
        ids.setdefault(d.id, d.line)
        if d.kind not in KINDS:
            flags.append(f"line {d.line}: {d.id} has kind {d.kind!r}, expected one of "
                         + ", ".join(sorted(KINDS)))
        if not STATUS_OK.match(d.status):
            flags.append(f"line {d.line}: {d.id} has status {d.status!r}, expected in force, "
                         "superseded or suspended by D-<n>, or executed (<report>)")
        if d.status.startswith(("executed", "superseded")):
            flags.append(f"line {d.line}: {d.id} is {d.status.split()[0]}: move it to ## Archived")
        if len(anchor[d.line - 1]) > MAX_ROW_CHARS:
            flags.append(f"line {d.line}: {d.id} row is {len(anchor[d.line - 1])} chars (max "
                         f"{MAX_ROW_CHARS}): one directive per row")
    for d in every.values():
        m = SUPERSEDED.search(d.status)
        if m and m.group(1) not in all_ids:
            flags.append(f"line {d.line}: {d.id} is superseded by {m.group(1)}, "
                         "which does not exist")
    in_force = [d for d in ds if d.kind == "objective" and d.status == "in force"]
    if len(in_force) != 1:
        names = ", ".join(d.id for d in in_force) or "none"
        flags.append(f"{len(in_force)} objectives in force ({names}): exactly one is expected")
    return flags


def newest_directive(text: str) -> str | None:
    dates = [d.date for d in directives(anchor_lines(text)) if DATE.match(d.date)]
    return max(dates) if dates else None


def check_dir(root: str, max_anchor_lines: int, stale_days: int = 14,
              today: datetime.date | None = None, max_anchor_bytes: int = 12000) -> list[str]:
    """check() on every focus file under root, plus stale active lines."""
    project = os.path.join(root, "PROJECT.md")
    files = ([project] if os.path.exists(project) else []) + sorted(
        glob.glob(os.path.join(root, "lines", "*.md")))
    flags = []
    today = today or datetime.date.today()
    for f in files:
        t = read(f) or ""
        flags += [f"{f}: {x}" for x in check(t, max_anchor_lines, max_anchor_bytes)]
        newest = newest_directive(t)
        if f != project and state(t) == "active" and newest:
            age = (today - datetime.date.fromisoformat(newest)).days
            if age > stale_days:
                flags.append(f"{f}: active, but its newest directive is {age} days old: ask the "
                             "PO whether it is still active, paused, or closed")
    flags += repeated_ids(root, files)
    dd = decisiones_dir_for(root)
    if dd is not None:
        dflags, _ = check_decisiones(dd, root)
        flags += dflags
    gestion_dir = os.path.dirname(os.path.abspath(focus_dir(root)))
    for ticket in sorted(glob.glob(os.path.join(gestion_dir, "*/tickets/*.md"))):
        _, errores = _cabecera_ticket(read(ticket) or "")
        flags.extend(f"{ticket}: {error}" for error in errores)
    gd = status_dir_for(root)
    if gd is not None and status is not None:
        flags += [f"tablero: {x}" for x in status.revisar(gd)]
    flags += decisiones_sin_fila(root, today)
    return flags


DECISION_DUENO_RE = re.compile(r"\[decisi[oó]n-due[ñn]o\]", re.IGNORECASE)


def decisiones_sin_fila(root: str, today: datetime.date | None = None) -> list[str]:
    """[decisión-dueño] del buzón y decisiones/*.md vigentes sin fila que los cite."""
    foco = focus_dir(root) if os.path.isdir(root) else os.path.dirname(os.path.abspath(root))
    archivos = ([os.path.join(foco, "PROJECT.md")] if os.path.isfile(os.path.join(foco, "PROJECT.md")) else []) + sorted(glob.glob(os.path.join(foco, "lines", "*.md")))
    fechas = [d.date for f in archivos for d in directives((read(f) or "").splitlines()) if DATE.match(d.date)]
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
                    if (not DECISION_DUENO_RE.search(msg.text or "") or not DATE.match(fecha)
                            or fecha <= ultima or (mid and mid.group(0) in citado)
                            or (not mid and msg.text in citado)):
                        continue
                    faltan.append(f"{pm}.md: [decisión-dueño] {mid.group(0) if mid else msg.id} ({fecha}) sin fila que lo cite")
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


CABECERA_TICKET = re.compile(r"^(?:\*\*(clase(?:-validada)?):\*\*|(clase(?:-validada)?):)[ \t]*(.*)$")


def _cabecera_ticket(text: str) -> tuple[dict[str, str], list[str]]:
    """Lee las claves de clase del primer bloque después del título."""
    campos, flags = {}, []
    clases = {"clase": {"bug", "mejora"},
              "clase-validada": set(roles.buzones_del_rol())}
    texto = text.lstrip()
    if texto.startswith("# "):
        texto = texto.partition("\n")[2].lstrip()
    for linea in texto.splitlines():
        if not linea.strip() or linea.startswith(("#", "```", "~~~")):
            break
        dato = CABECERA_TICKET.fullmatch(linea)
        if dato is None:
            continue
        clave = dato[1] or dato[2]
        valor = dato[3].strip()
        admitidos = clases[clave]
        if clave in campos:
            flags.append(f"cabecera {clave}: clave repetida")
        if valor not in admitidos:
            flags.append(f"cabecera {clave}: {valor!r}, se admite " + " o ".join(sorted(admitidos)))
        campos[clave] = valor
    return campos, flags


def errores_cabecera(texto: str) -> list[str]:
    """Errores de la cabecera de clase de un ticket, sin copiar el regex.

    Único acceso público: `check` y `alta` ven los mismos errores que
    `clase_ticket` usa para degradar a `mejora`.
    """
    return _cabecera_ticket(texto)[1]


def clase_ticket(path: str | os.PathLike | None) -> str:
    """Solo un ticket con cabecera válida y validación del PO tiene clase bug."""
    texto = read(path) if path is not None else None
    campos, flags = _cabecera_ticket(texto or "")
    if (not flags and campos.get("clase") == "bug"
            and campos.get("clase-validada") in roles.buzones_del_rol()):
        return "bug"
    return "mejora"


def status_dir_for(focus_root: str) -> str | None:
    """La gestión con epic-*/STATUS.md junto a este focus (TABLERO-EN-CODIGO).

    El tablero lo mueve el código: `check` también marca las filas con estado
    fuera del flujo de `status.FLUJO`. Sin epic-*/STATUS.md no hay tablero que
    revisar (fixtures)."""
    if not os.path.isdir(focus_root):
        return None
    cands = []
    if os.path.basename(os.path.abspath(focus_root)) == "focus":
        cands.append(os.path.dirname(os.path.abspath(focus_root)))
    cands.append(focus_root)
    for c in cands:
        if glob.glob(os.path.join(c, "epic-*", "STATUS.md")):
            return c
    return None


def decisiones_dir_for(focus_root: str) -> str | None:
    """The sibling decisiones/ of a focus folder (gestion layout), or None."""
    anchor_root = focus_dir(focus_root) if os.path.isdir(focus_root) else \
        os.path.dirname(os.path.abspath(focus_root))
    cand = os.path.join(os.path.dirname(os.path.abspath(anchor_root)), "decisiones")
    return cand if os.path.isdir(cand) else None


# The pruning rule also covers decisiones/: every file carries estado:/reemplazada-por:/caduca:.
DECISION_STATES = {"vigente", "cumplida", "reemplazada", "temporal", "mixta"}
# A caduca: line where the PO already marked the condition as met (the lint cannot
# evaluate prose like «X en main»: the PO's word is the signal).
CADUCA_CUMPLIDA = re.compile(r"\b(caducad[ao]|vencid[ao])\w*", re.IGNORECASE)


def decision_header(text: str, name: str) -> str | None:
    """Value of a "name: value" header line, or None."""
    m = re.search(rf"^{name}:\s*(.*?)\s*$", text, re.M)
    return m.group(1) if m else None


def tickets_header(text: str) -> list[str]:
    """Ids de los tickets de un plan, en orden (`tickets: A, B, C`)."""
    raw = decision_header(text, "tickets")
    if not raw or raw in ("-", "—"):
        return []
    return [t for t in re.split(r"[,\s]+", raw.strip()) if t]


def en_main(estado: str) -> bool:
    """¿La celda del tablero dice que la entrega está en origin/main?"""
    return (estado or "").strip().lower().startswith("closed")


def avance_plan(tickets: list[str], estados: dict[str, str],
                motivos: dict[str, str] | None = None) -> dict:
    """Avance derivado de un plan: cuántos tickets están en main y cuál sigue.

    `estados` y `motivos` los aporta el llamador (proyección o lint); aquí solo
    se combinan, sin leer tableros ni git. Un ticket sin fila cuenta como no
    cerrado: un falso `pending` solo aparece en la lista (D7).
    """
    sigue = next((t for t in tickets if not en_main(estados.get(t, ""))), None)
    motivo = ((motivos or {}).get(sigue) if sigue else None) \
        or (estados.get(sigue) if sigue else None) or "sin fila"
    return {refmain.NOMBRE: sum(1 for t in tickets if en_main(estados.get(t, ""))),
            "total": len(tickets), "sigue": sigue, "motivo": motivo}


def estados_tablero(focus_root: str) -> dict[str, str]:
    """Estado derivado de cada fila del tablero hermano (clave: ticket).

    Un solo punto de lectura: `inbox._filas_status` ya deriva `closed` cuando el
    recibo está en main (`status.MOTIVOS`), igual que hace la proyección. Sin
    tablero no hay avance; sin `inbox` importable (focus aislado) se leen las
    celdas escritas, que es el mismo formato.
    """
    gd = status_dir_for(focus_root)
    if gd is None:
        return {}
    try:
        import inbox  # perezoso: inbox no importa focus, no hay ciclo
        return {t: inbox._estado(celdas) for _, t, celdas in inbox._filas_status(gd)}
    except ImportError:  # pragma: no cover - focus cargado sin scripts/ en sys.path
        estados: dict[str, str] = {}
        for ruta in sorted(glob.glob(os.path.join(gd, "epic-*", "STATUS.md"))):
            for linea in (read(ruta) or "").splitlines():
                celdas = [c.strip() for c in linea.strip().strip("|").split("|")]
                if len(celdas) >= 4:
                    m = re.match(r"([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)", celdas[0])
                    if m:
                        estados[m.group(1)] = celdas[3]
        return estados


def check_decisiones(dec_dir: str, focus_root: str) -> tuple[list[str], list[str]]:
    """Lint the pruned decisiones/ tree. Returns (flags, avisos).

    Flags (exit 1): a decision without estado:, a reemplazada without reemplazada-por:
    or outside decisiones/archivadas/, a cumplida outside archivadas/, a temporal without
    caduca:, a caduca: the PO already marked as met (caducada/vencida: archive the
    decision or update the condition), and a focus directive in force or a vigente
    decision citing a superseded id or a reemplazada file. A temporal whose condition
    is still live is an AVISO: the condition is prose and the PO verifies it. A vigente
    plan (`tickets: A, B, C`) prints its `[x]`/`[ ]` advance as AVISO, and «archívalo»
    when everything is closed.
    """
    flags: list[str] = []
    avisos: list[str] = []
    arch = os.path.join(dec_dir, "archivadas")
    paths = sorted(glob.glob(os.path.join(dec_dir, "*.md")))
    paths += sorted(glob.glob(os.path.join(arch, "*.md"))) if os.path.isdir(arch) else []
    estados = estados_tablero(focus_root)
    replaced_stems: set[str] = set()
    vigentes: list[tuple[str, str]] = []
    for f in paths:
        t = read(f) or ""
        archived = os.path.dirname(os.path.abspath(f)) == os.path.abspath(arch)
        estado = decision_header(t, "estado")
        if estado is None:
            flags.append(f"{f}: no 'estado:' line (vigente, cumplida, reemplazada, temporal, mixta)")
            continue
        if estado not in DECISION_STATES:
            flags.append(f"{f}: estado {estado!r}: expected one of "
                         + ", ".join(sorted(DECISION_STATES)))
            continue
        if estado == "reemplazada":
            replaced_stems.add(os.path.basename(f)[:-3] if f.endswith(".md") else os.path.basename(f))
            rp = (decision_header(t, "reemplazada-por") or "").strip()
            if not rp or rp in ("-", "—"):
                flags.append(f"{f}: reemplazada without 'reemplazada-por:': name the decision "
                             "that replaces it")
            if not archived:
                flags.append(f"{f}: reemplazada outside decisiones/archivadas/: move it there")
        elif estado == "cumplida":
            if not archived:
                flags.append(f"{f}: cumplida outside decisiones/archivadas/: move it there")
        else:
            cad = (decision_header(t, "caduca") or "").strip()
            if cad and cad not in ("-", "—") and CADUCA_CUMPLIDA.search(cad):
                flags.append(f"{f}: caduca cumplida ({cad}): archiva la decisión o actualiza "
                             "la condición")
            elif estado == "temporal":
                if not cad or cad in ("-", "—"):
                    flags.append(f"{f}: temporal without 'caduca:': write the literal condition")
                else:
                    avisos.append(f"{f}: temporal: caduca {cad} (la verifica el PO)")
        if estado == "vigente":
            vigentes.append((f, t))
            tickets = tickets_header(t)
            if tickets:
                av = avance_plan(tickets, estados)
                avisos.append(f"{f}: plan {av[refmain.NOMBRE]}/{av['total']} en main")
                for tkt in tickets:
                    marca = "x" if en_main(estados.get(tkt, "")) else " "
                    nota = f" ({av['motivo']})" if tkt == av["sigue"] else ""
                    avisos.append(f"  [{marca}] {tkt}{nota}")
                if av["sigue"] is None:
                    avisos.append(f"{f}: archívalo: {av['total']}/{av['total']} en main")
    replaced_ids = _replaced_ids(focus_root)
    texts = _citing_texts(focus_root, vigentes)
    for stem in sorted(replaced_stems):
        for f, line in texts:
            # Declaring the replacement («reemplaza a X») is compliance, not drift.
            if stem in line and not REPLACEMENT_DECL.search(line):
                flags.append(f"{f}: cites reemplazada {stem}.md: point at its replacement instead")
    for rid in sorted(replaced_ids):
        pat = re.compile(rf"(?<![A-Z0-9-]){re.escape(rid)}(?![0-9])")
        for f, line in texts:
            if pat.search(line) and not REPLACEMENT_DECL.search(line):
                flags.append(f"{f}: cites replaced {rid}: point at the directive in force instead")
    return flags, avisos


def _replaced_ids(focus_root: str) -> set[str]:
    """Ids the focus marks superseded or suspended: citing them is drift."""
    out = set()
    root = focus_dir(focus_root) if os.path.isdir(focus_root) else \
        os.path.dirname(os.path.abspath(focus_root))
    files = ([os.path.join(root, "PROJECT.md")] if os.path.isfile(os.path.join(root, "PROJECT.md"))
             else []) + sorted(glob.glob(os.path.join(root, "lines", "*.md")))
    for f in files:
        for d in directives((read(f) or "").splitlines()):
            if d.status.startswith(("superseded", "suspended")):
                out.add(d.id)
    return out


def _citing_texts(focus_root: str, vigentes: list[tuple[str, str]]
                  ) -> list[tuple[str, str]]:
    """Lines that must not rely on replaced ids or files: vigente decision lines plus
    the words of in-force directives (their Supersedes cell names the old id on purpose)."""
    out = []
    for f, t in vigentes:
        out += [(f, line) for line in t.splitlines()]
    root = focus_dir(focus_root) if os.path.isdir(focus_root) else \
        os.path.dirname(os.path.abspath(focus_root))
    for f in ([os.path.join(root, "PROJECT.md")]
              if os.path.isfile(os.path.join(root, "PROJECT.md")) else []) + sorted(
              glob.glob(os.path.join(root, "lines", "*.md"))):
        t = read(f) or ""
        rows = anchor_lines(t)
        cols: list[str] | None = None
        in_force = {d.line for d in directives(rows) if d.status == "in force"}
        for n, line in enumerate(rows, 1):
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if cells and cells[0] == "Id":
                cols = cells
            elif n in in_force:
                if cols and "Human's words" in cols and len(cells) == len(cols):
                    out.append((f, cells[cols.index("Human's words")]))
                else:
                    out.append((f, line))
    return out


REPLACEMENT_DECL = re.compile(r"reemplaz\w*|superseded by|suspended by", re.I)


# Project-local list of ids that already repeated across files before ids had to be unique.
# One id per line; `#` starts a comment. New ids never go here: renumber instead.
REPEATED_OK = ".d-repetidos"


def repeated_ids(root: str, files: list[str]) -> list[str]:
    """A D-<n> is the PO's words once: the same id in two files makes `superseded by` ambiguous."""
    where: dict[str, list[str]] = {}
    for f in files:
        for d in directives((read(f) or "").splitlines()):
            where.setdefault(d.id, []).append(f)
    allowed = {line.split("#")[0].strip() for line in
               (read(os.path.join(root, REPEATED_OK)) or "").splitlines()}
    return [f"{ident} is used in {', '.join(sorted(set(fs)))}: renumber the newer one to the "
            "next free id across the focus folder"
            for ident, fs in sorted(where.items()) if len(set(fs)) > 1 and ident not in allowed]


# Append-only ledger of claimed ids, one "PREFIX<TAB>n<TAB>by<TAB>date" per line, kept under the
# focus folder. Every id a PM hands out (D-<n>, SIM-<n>, a migration number) goes through claim().
CLAIMS = ".ids"
SKIP_DIRS = {".git", "node_modules", ".next"}


def used_numbers(repo: str, prefix: str, pattern: str | None) -> set[int]:
    """Numbers already taken: by files under repo, by focus directives (D), and by the ledger."""
    gr = gestion.raiz_gestion(repo) if gestion else repo
    nums: set[int] = set()
    if pattern:  # e.g. db/migrations/*.sql: the number is the basename's leading digits
        for path in glob.glob(os.path.join(repo, pattern)):
            m = re.match(r"\d+", os.path.basename(path))
            if m:
                nums.add(int(m.group()))
    else:
        name = re.compile(rf"(?<![A-Za-z]){re.escape(prefix)}-(\d+)")
        for _, dirs, files in os.walk(repo):
            dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
            nums.update(int(n) for f in files for n in name.findall(f))
        if prefix == "D":
            focus_dir = os.path.join(gr, "focus")
            for f in [os.path.join(focus_dir, "PROJECT.md")] + glob.glob(
                    os.path.join(focus_dir, "lines", "*.md")):
                for d in directives((read(f) or "").splitlines()):
                    m = re.match(r"D-(\d+)", d.id)
                    if m:
                        nums.add(int(m.group(1)))
    for line in (read(os.path.join(gr, "focus", CLAIMS)) or "").splitlines():
        cols = line.split("\t")
        if len(cols) >= 2 and cols[0] == prefix and cols[1].isdigit():
            nums.add(int(cols[1]))
    return nums


def claim(repo: str, prefix: str, by: str, pattern: str | None = None) -> str:
    """Hand out the next free number for prefix, atomically across concurrent PMs."""
    import fcntl
    gr = gestion.raiz_gestion(repo) if gestion else repo
    ledger = os.path.join(gr, "focus", CLAIMS)
    os.makedirs(os.path.dirname(ledger), exist_ok=True)
    with open(ledger, "a+") as fh:
        fcntl.flock(fh, fcntl.LOCK_EX)  # released when the file closes
        n = max(used_numbers(repo, prefix, pattern), default=0) + 1
        fh.write(f"{prefix}\t{n}\t{by}\t{datetime.date.today().isoformat()}\n")
    return f"{n:03d}" if pattern else f"{prefix}-{n}"


# ARCHIVAR-MECANICO: mover y renumerar, nunca resumir ni editar las palabras del dueño.
NOTA_ARCHIVAR = "<!-- FOCO-ARCHIVAR:"


def _celdas(linea: str) -> list[str]: return [c.strip() for c in linea.strip().strip("|").split("|")]


def _columnas(linea: str) -> list[str] | None:
    c = _celdas(linea)
    return c if c and c[0] == "Id" else None


def _archivos_foco(root: str) -> list[str]:
    d = focus_dir(root)
    return ([os.path.join(d, "PROJECT.md")] if os.path.isfile(os.path.join(d, "PROJECT.md")) else []) + sorted(glob.glob(os.path.join(d, "lines", "*.md")))


def _estado_fila(linea: str, columnas: list[str] | None) -> str:
    c = _celdas(linea)
    return c[columnas.index("Status")] if columnas and "Status" in columnas and len(c) == len(columnas) else (c[-1] if c else "")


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
            if not c or not re.fullmatch(DID, c[0]): continue
            fecha = c[columnas.index("Date")] if columnas and "Date" in columnas and len(c) == len(columnas) else c[-2]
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
        if not c or not re.fullmatch(DID, c[0]): continue
        estado = _estado_fila(lines[i], columnas)
        relevo = re.match(rf"superseded by ({DID})", estado)
        if estado == "in force" or (relevo and estados.get(relevo.group(1)) != "in force"):
            continue
        mover.append(i)
    if not (mover or notas):
        return texto, []
    quedan = [l for i, l in enumerate(lines[:inicio]) if i not in mover]
    movidas = [lines[i] for i in mover]
    tabla, sep = "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |", "|---|---|---|---|---|---|---|"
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
    vistos = {_celdas(l)[0] for l in resto[inicio_arch:fin] if _celdas(l) and re.fullmatch(DID, _celdas(l)[0])}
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
        for f, n, _fecha, _estado in sorted(filas, key=lambda x: (x[2], x[0], x[1]))[1:]:  # conserva el más antiguo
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
        notas = [f"{NOTA_ARCHIVAR} {v} → {n} -->" for (archivo, _i), (v, n) in renombrados.items() if archivo == f]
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


def main(argv: list[str] | None = None) -> int:
    import relay  # local: la identidad del turno la lee relay, no este módulo
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("anchor", help="print the anchors a PM must hold")
    a.add_argument("path", help="the focus folder (PROJECT.md, lines/), or one file")
    a.add_argument("--line", default=relay.linea_turno(),
                   help="the line of work this PM runs (default: the turn's line)")
    h = sub.add_parser("hook", help="for the harness SessionStart hook: reads the event's JSON "
                                    "on stdin")
    h.add_argument("path", help="the focus folder")
    c = sub.add_parser("check", help="flag what lets the objective drift")
    c.add_argument("file", help="the focus folder, or one file")
    c.add_argument("--max-anchor-lines", type=int, default=60)
    c.add_argument("--max-anchor-bytes", type=int, default=12000)
    c.add_argument("--stale-days", type=int, default=14)
    k = sub.add_parser("claim", help="hand out the next free id (D, SIM, GRU, a migration number)")
    k.add_argument("prefix", help="D, SIM, GRU, ... or a name for numbered files (with --files)")
    k.add_argument("--by", required=True, help="who claims it (PM-x)")
    k.add_argument("--repo", default=".", help="the project root (holds focus/)")
    k.add_argument("--files", help="glob of numbered files, e.g. 'db/migrations/*.sql'")
    v = sub.add_parser("archivar", help="mueve filas no vigentes y renumera ids, sin resumir")
    v.add_argument("path", help="la carpeta focus (PROJECT.md y lines/)")
    v.add_argument("--dry-run", action="store_true", help="informa sin escribir")
    args = ap.parse_args(argv)

    if args.cmd == "claim":
        print(claim(args.repo, args.prefix, args.by, args.files))
        return 0
    if args.cmd == "archivar":
        for cambio in archivar(args.path, dry=args.dry_run):
            print(cambio)
        return 0
    if args.cmd == "anchor":
        print(anchor(args.path, args.line or None))
        return 0
    if args.cmd == "hook":
        try:
            event = json.load(sys.stdin)
            event = event if isinstance(event, dict) else {}
        except ValueError:
            event = {}
        try:
            # Alias de compatibilidad: el ancla la imprime solo `relay ancla`.
            out = (relay.ancla_texto(args.path)
                   if (event.get("hook_event_name") or "SessionStart") == "SessionStart" else "")
        except Exception as e:  # a hook must never block the session
            out = f"[focus] hook error: {e}"
        if out:
            print(out)
        return 0
    if os.path.isdir(args.file):
        flags = check_dir(args.file, args.max_anchor_lines, args.stale_days,
                          max_anchor_bytes=args.max_anchor_bytes)
        dd = decisiones_dir_for(args.file)
        avisos = check_decisiones(dd, args.file)[1] if dd is not None else []
    else:
        text = read(args.file)
        if text is None:
            print(f"error: cannot read {args.file}", file=sys.stderr)
            return 2
        if os.path.basename(os.path.dirname(args.file)) == "tickets":
            _, flags = _cabecera_ticket(text)
        else:
            flags = check(text, args.max_anchor_lines, args.max_anchor_bytes)
        avisos = []
    for flag in flags:
        print(f"FLAG {flag}")
    for aviso in avisos:
        print(f"AVISO {aviso}")
    if not flags:
        print("ok")
    return 1 if flags else 0


if __name__ == "__main__":
    sys.exit(main())
