#!/usr/bin/env python3
"""Move what is done out of the files agents read every turn. It moves, never deletes,
salvo la ventana de duraciones, que se descarta por decisión del dueño.

    archivar.py <repo>              archiva buzones y logs, una línea por movimiento
    archivar.py <repo> --tableros   incluye STATUS/focus; ejecutar sin editores activos
    archivar.py <repo> --dry-run    say what it would move, touch nothing

- Mailboxes `inbox/<name>.md`: rows already read whose read stamp (else sent) is older than
  INBOX_HOURS go to `inbox/archivo/<name>-AAAA-MM.md`, by the month they were sent. An unread row
  never moves, and neither does the newest row: `send` numbers from the highest id in the file, so
  keeping it keeps ids from being handed out twice.
- `inbox/.wakes.log` y todo registro `append` del catálogo (`scripts/registros.py`):
  líneas con sello más viejo que RETENCION_DIAS van al archivo mensual
  `<nombre>-AAAA-MM.<ext>`, agrupadas por el mes de SU sello. El vivo se
  reescribe en el mismo inode y bajo el mismo flock, así que ni un append
  concurrente ni un `Cursor` ya abierto pierden líneas. Las ventanas de
  `pulso` miran ~48 h hacia atrás, menos que la retención de 7 días.
- `.sesiones/duraciones-tests.jsonl`: se recorta a las últimas `VENTANA_TEST`
  corridas por test; lo recortado se DESCARTA (decisión del dueño 2026-11-26),
  sin archivo mensual. El tope por test no mira la historia.
- `epic-*/STATUS.md`: `closed` rows go to `STATUS-archivo.md` next to it, except the KEEP_CLOSED
  most recently updated, which stay as context.
- `focus/**/*.md`: directives whose status starts with `executed` or `superseded` move from the
  table above `## Archived` to the table below it, which focus.py never loads.
- receipts (`*.delivery`) in the `inbox` queue: terminal receipts whose ticket is in
  `STATUS-archivo.md` and not in `STATUS.md` move to the queue's `archivo/AAAA-MM/`, with their log line. `*.blocked` follow
  the same ticket criterion or age out after BLOCKED_DAYS. The single reader (`dw.nucleo.recibos`)
  also sees the archive, and removing the log line keeps an archived request out of the cupo when
  the harness port is down. Move, never delete.
- el `log` de la cola (lanzamientos): lines with a terminal certificate (a FINAL `.delivery`, live or
  archived, or `<id>.json.discarded`) and a stamp older than LANZAR_LOG_HORAS go to
  `archivo/log-AAAA-MM`, by the month of their stamp, with a verified backup first
  (`archivo/log-respaldo-AAAAMMDD-HHMMSS`). No id, no stamp, or broken: stays live,
  never lost. The single reader (`core.records.historial_lanzamientos`) also sees the
  archive; `launch_records` stays live-only. Move, never delete.

The archive is written before the live file, and a row already in the archive is not written
again, so a crash or a second run leaves a duplicate at worst, never a loss. In buzones the dedup
is by id; in `.wakes.log` two identical lines are legitimate and are both written. Nothing is
committed: whoever commits a file commits its archive too. The barrido del núcleo runs it. Why
(D-283, 2026-11-03): inbox/PO.md held 107 KB with no unread row, and agents read STATUS.md
555 times in 24 hours, most of it closed rows.
"""
from __future__ import annotations

import datetime
import fcntl
import functools
import glob
import json
import os
import re
import sys

from core import paths as _paths  # rutas del paquete movido
sys.path.insert(0, str(_paths.SCRIPTS))
import gate.boundary as frontera  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.config as gestion  # noqa: E402
from core.paths import queue_dir  # noqa: E402 (COLA-RUTA-EN-CORE)

INBOX_HOURS = 48     # owner decision
RETENCION_DIAS = 7   # decisión del dueño, también para `.wakes.log`
KEEP_CLOSED = 5
BLOCKED_DAYS = 7
DONE = re.compile(r"^(executed|superseded)", re.IGNORECASE)
ROW = re.compile(r"^\|.*\|\s*$")
STAMP = re.compile(r"^\d{4}-\d{2}-\d{2} \d{2}:\d{2}")
TICKET_RE = re.compile(r"^[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+(?:\s|\Z)")


def cells(line: str) -> list[str]:
    return [c.strip() for c in inbox.CELL.split(line.strip()[1:-1])]


def append_new(path: str, lines: list[str], header: str, dry: bool,
               dedup: bool = True) -> int:
    """Append the lines not already in path; `dedup=False` keeps identical log lines."""
    try:
        with open(path, encoding="utf-8") as f:
            have = set(f.read().splitlines())
    except FileNotFoundError:
        have = None
    new = [l for l in lines if not dedup or l not in (have or set())]
    if new and not dry:
        inbox.crear_dir_estado(os.path.dirname(path))
        with inbox.abrir_estado(path, "a", encoding="utf-8") as f:
            f.write(("" if have is not None else header) + "\n".join(new) + "\n")
    return len(new)


def mailboxes(root: str, now: datetime.datetime, dry: bool) -> list[str]:
    done = []
    for name in inbox.mailboxes(root):
        def change(text: str, name=name):
            msgs = inbox.parse(text)
            top = max((int(m.id[2:]) for m in msgs), default=0)
            old = [m for m in msgs if not m.unread and int(m.id[2:]) != top
                   and (inbox.age_hours(m.read if STAMP.match(m.read) else m.sent, now) or 0)
                   > INBOX_HOURS]
            by_month: dict[str, list[str]] = {}
            for m in old:
                by_month.setdefault(m.sent[:7], []).append(m.row())
            for month, rows in by_month.items():
                path = os.path.join(root, "archivo", f"{name}-{month}.md")
                append_new(path, rows, inbox.HEADER.format(pm=f"{name} (archivo {month})"), dry)
            gone = {m.id for m in old}
            keep = [l for l in text.splitlines()
                    if not ((r := inbox.ROW.match(l)) and r.group(1) in gone)]
            return (text if dry else "\n".join(keep) + "\n"), len(old)

        if dry:
            with open(inbox.path_of(root, name), encoding="utf-8") as f:
                n = change(f.read())[1]
        else:
            n = inbox._locked_update(inbox.path_of(root, name), change)
        if n:
            done.append(f"{name}: {n} filas leídas a inbox/archivo/")
    return done


def _ruta_archivo(vivo: str, nombre: str, mes: str) -> str:
    """Destino mensual al lado del vivo: `wakes-AAAA-MM.log` o `<nombre>-AAAA-MM.ext`."""
    base = "wakes" if nombre == "wakes" else nombre
    return os.path.join(os.path.dirname(vivo), "archivo",
                        f"{base}-{mes}{os.path.splitext(vivo)[1]}")


def podar_registros(root: str, now: datetime.datetime, dry: bool,
                    nombres=None) -> list[str]:
    """Poda por sello los registros `append` del catálogo y `.wakes.log`.

    El mes de cada línea sale de SU sello (`registros.sello_registro`), nunca
    del calendario ni del mtime: un registro que cruza de mes reparte sus
    líneas entre dos archivos sin alterar las ventanas de `pulso`. El archivo
    vivo se reescribe en el mismo inode, con el mismo flock que el append, y
    el archivo mensual se escribe ANTES: una segunda pasada a lo sumo duplica,
    nunca pierde. Las líneas sin sello se quedan vivas para no perderlas.
    """
    import core.records as registros

    gestion = registros.gestion_de(root)
    if nombres is None:
        nombres = [n for n, esp in registros.REGISTROS.items()
                   if esp.retencion == "append"] + ["wakes"]
    limite = now.timestamp() - RETENCION_DIAS * 86400
    done = []
    for nombre in nombres:
        esp = registros.REGISTROS[registros._catalogo(nombre)]
        path = os.path.join(gestion, *esp.ruta.split("/"))
        if nombres is not None and not os.path.exists(path):
            # Los llamadores históricos de `wakes` pasan el buzón, no la
            # gestión; el vivo y su archivo quedan juntos en ese directorio.
            path = os.path.join(os.path.abspath(root), os.path.basename(esp.ruta))
        try:
            f = open(path, "r" if dry else "r+", encoding="utf-8")
        except (FileNotFoundError, IsADirectoryError):
            continue
        with f:
            fcntl.flock(f, fcntl.LOCK_SH if dry else fcntl.LOCK_EX)
            try:
                lineas = f.read().splitlines()
                quedan, por_mes = [], {}
                for linea in lineas:
                    t = registros.sello_registro(nombre, linea)
                    if t is None or t > limite:
                        quedan.append(linea)
                    else:
                        por_mes.setdefault(registros.mes(t, now), []).append(linea)
                if not por_mes:
                    continue
                escritas = 0
                for mes, filas in por_mes.items():
                    # Dos líneas iguales son dos decisiones: nunca se deduplica.
                    escritas += append_new(_ruta_archivo(path, nombre, mes),
                                           filas, "", dry, dedup=False)
                if not dry:
                    f.seek(0)
                    f.write("\n".join(quedan) + ("\n" if quedan else ""))
                    f.truncate()
            finally:
                fcntl.flock(f, fcntl.LOCK_UN)
        rotulo = ".wakes.log" if nombre == "wakes" else nombre
        destino = "inbox/archivo/" if nombre == "wakes" else "archivo/"
        done.append(f"{rotulo}: {escritas} líneas a {destino}")
    return done


# `wakes` era el podador especial de `.wakes.log`; su cuerpo ya no existe:
# el genérico lo cubre con el mismo nombre de archivo mensual y retención.
wakes = functools.partial(podar_registros, nombres=("wakes",))


def statuses(repo: str, dry: bool) -> list[str]:
    done = []
    gr = gestion.raiz_gestion(repo)
    for path in sorted(glob.glob(os.path.join(gr, "epic-*", "STATUS*.md"))):
        if path.endswith("-archivo.md"):
            continue
        with open(path, encoding="utf-8") as f:
            text = f.read()
        lines = text.splitlines()
        head = next((i for i, l in enumerate(lines)
                     if ROW.match(l) and ("State" in cells(l) or "Estado" in cells(l)) and i + 1 < len(lines)
                     and lines[i + 1].startswith("|---")), None)
        if head is None:
            continue
        cols = cells(lines[head])
        # admite State y Estado
        state_name = "State" if "State" in cols else ("Estado" if "Estado" in cols else None)
        if state_name is None:
            continue
        state, upd = cols.index(state_name), (cols.index("Updated") if "Updated" in cols else (cols.index("Actualizado") if "Actualizado" in cols else None))
        rows = [(i, cells(l)) for i, l in enumerate(lines) if i > head + 1 and ROW.match(l)]
        # avisa filas mal formadas sin moverlas (longitud distinta)
        for i, c in rows:
            if len(c) != len(cols):
                print(f"warn: {os.path.relpath(path, repo)}:{i+1} fila mal formada len {len(c)} != {len(cols)}: {lines[i][:80]}", file=sys.stderr)
        closed = [(i, c) for i, c in rows if len(c) == len(cols) and c[state].startswith("closed")]
        closed.sort(key=lambda r: (r[1][upd] if upd is not None else "", r[0]))
        moving = sorted(i for i, _ in closed[:max(0, len(closed) - KEEP_CLOSED)])
        if not moving:
            continue
        archive = os.path.join(os.path.dirname(path), "STATUS-archivo.md")
        header = (f"# Archivo de {os.path.basename(os.path.dirname(path))}\n\nFilas closed que "
                  f"salieron de STATUS.md. Nunca se editan.\n\n{lines[head]}\n{lines[head + 1]}\n")
        append_new(archive, [lines[i] for i in moving], header, dry)
        if not dry:
            import board.status as status
            gone = set(moving)
            quedan = [l for i, l in enumerate(lines) if i not in gone]
            if text.endswith("\n"):
                quedan.append("")
            if status.archivar_filas(path, quedan) != "ok":
                print(f"warn: {path}: STATUS movido por otro proceso; se reintenta en la próxima pasada",
                      file=sys.stderr)
                continue
        done.append(f"{os.path.relpath(path, repo)}: {len(moving)} filas closed a STATUS-archivo.md")
    return done


def _tickets_de_status(repo: str) -> tuple[set[str], set[str]]:
    """(tickets en STATUS-archivo, tickets en STATUS vivo) de todas las épicas."""
    gr = gestion.raiz_gestion(repo)
    archivados: set[str] = set()
    vivos: set[str] = set()
    for path in sorted(glob.glob(os.path.join(gr, "epic-*", "STATUS*.md"))):
        if path.endswith("-archivo.md"):
            destino = archivados
        elif os.path.basename(path) == "STATUS.md":
            destino = vivos
        else:
            continue  # STATUS-FASE2.md y variantes no son el tablero vivo
        with open(path, encoding="utf-8") as f:
            for linea in f:
                if not ROW.match(linea):
                    continue
                m = TICKET_RE.match(cells(linea)[0])
                if m:
                    destino.add(m.group(0).rstrip())
    return archivados, vivos


# M-2354: los lectores de otros módulos entran por aquí, no por el privado.
def tickets_de_status(repo: str) -> tuple[set[str], set[str]]:
    """(tickets en STATUS-archivo, tickets en STATUS vivo) de todas las épicas."""
    return _tickets_de_status(repo)


def _id_de(linea: str) -> str | None:
    try:
        datos = json.loads(linea)
    except (OSError, ValueError):
        return None
    return datos.get("id") if isinstance(datos, dict) else None


def _poda_recibos(repo: str, now: datetime.datetime, dry: bool) -> list[str]:
    """Poda la cola: recibos terminales de tickets archivados y su línea del log.

    Mover, nunca borrar: si el destino ya existe se deja el origen (un duplicado
    es el peor caso, nunca una pérdida). La línea del log se archiva con el
    recibo porque `estado_pedido` usa su existencia como atajo a terminal: sin
    ella, con el puerto caído el pedido daría `desconocido` y subiría el cupo.
    """
    from core.records import FINAL, LANZAR_DIR  # CORTE-CAPAS-BOARD: lectura pura en capa 0
    import core.records as registros

    root = os.path.join(gestion.raiz_gestion(repo), "inbox")
    qdir = queue_dir(root)
    if not os.path.isdir(qdir):
        return []
    archivados, vivos = _tickets_de_status(repo)
    objetivo = archivados - vivos

    log = os.path.join(qdir, "log")
    try:
        with open(log, encoding="utf-8") as f:
            lineas_log = f.read().splitlines()
    except OSError:
        lineas_log = []
    por_id = {}
    for linea in lineas_log:
        pid = _id_de(linea)
        if pid:
            por_id[pid] = json.loads(linea)

    # (origen, destino, mes, id del pedido) para cada registro que sale.
    salidas: list[tuple[str, str, str, str]] = []
    for path in sorted(glob.glob(os.path.join(qdir, "*.delivery"))):
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if not isinstance(datos, dict) or datos.get("status") not in FINAL:
            continue
        pid = datos.get("id") or os.path.basename(path)[:-len(".delivery")]
        ticket = datos.get("ticket") or str(pid).split("--", 1)[0]
        if ticket not in objetivo:
            continue
        mes = registros.mes((por_id.get(pid) or {}).get("ts"), now, path)
        salidas.append((path, os.path.join(qdir, "archivo", mes, os.path.basename(path)), mes, pid))

    for path in sorted(glob.glob(os.path.join(qdir, "*.blocked"))):
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            datos = {}
        if not isinstance(datos, dict):
            datos = {}
        pid = datos.get("id") or os.path.basename(path).split("--", 1)[0].removesuffix(".json")
        ticket = datos.get("ticket") or str(pid).split("--", 1)[0]
        sello = datos.get("ts") or datos.get("created")
        ep = None if sello is None else registros.epoch(sello)
        viejo = ep is not None and (now.timestamp() - ep) > BLOCKED_DAYS * 86400
        if ticket not in objetivo and not viejo:
            continue
        mes = registros.mes(sello, now, path)
        salidas.append((path, os.path.join(qdir, "archivo", mes, os.path.basename(path)), mes, pid))

    movidos: dict[str, str] = {}  # id → mes de los que efectivamente se movieron
    for src, dst, mes, pid in salidas:
        if os.path.exists(dst):
            continue  # el archivo ya tiene ese registro: no se sobrescribe nada
        if not dry:
            inbox.crear_dir_estado(os.path.dirname(dst))
            inbox.mover_estado(src, dst)
        movidos[pid] = mes

    if not movidos:
        return []
    done = [f"{LANZAR_DIR}: {len(movidos)} registros a {LANZAR_DIR}/archivo/AAAA-MM/"]
    quedan = [linea for linea in lineas_log if _id_de(linea) not in movidos]
    archivadas = [linea for linea in lineas_log if _id_de(linea) in movidos]
    for mes in sorted(set(movidos.values())):
        lineas = [l for l in archivadas if movidos.get(_id_de(l)) == mes]
        append_new(os.path.join(qdir, "archivo", mes, "log"), lineas, "", dry)
    if not dry and archivadas:
        with inbox.abrir_estado(log, "r+", encoding="utf-8") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            try:
                actuales = f.read().splitlines()
                finales = [l for l in actuales if _id_de(l) not in movidos]
                f.seek(0)
                f.write("\n".join(finales) + ("\n" if finales else ""))
                f.truncate()
            finally:
                fcntl.flock(f, fcntl.LOCK_UN)
    done.append(f"{LANZAR_DIR}/log: {len(archivadas)} líneas a {LANZAR_DIR}/archivo/AAAA-MM/log")
    return done


LANZAR_LOG_HORAS = 48   # igual que INBOX_HOURS: el panel de ayer sigue viendo lo reciente


def _finales_lanzar(qdir: str) -> set[str]:
    """Ids con certificado terminal: recibo `.delivery` en FINAL (vivo o
    archivado) o `<id>.json.discarded` (vivo o archivado).

    Solo certificado, sin máquina de estados (fuera de alcance del ticket):
    lo archivable hoy es lo que ya tiene su recibo final o su descarte.
    """
    import core.records as registros
    from core.records import FINAL

    finales: set[str] = set()
    try:
        for pid, datos, _ in registros.recibos(os.path.dirname(qdir)):
            if isinstance(datos, dict) and datos.get("status") in FINAL:
                finales.add(pid)
    except OSError:
        pass
    for patron in (os.path.join(qdir, "*.json.discarded"),
                   os.path.join(qdir, "archivo", "**", "*.json.discarded")):
        for path in glob.glob(patron, recursive=True):
            finales.add(os.path.basename(path)[: -len(".json.discarded")])
    return finales


def lanzar_log(repo: str, now: datetime.datetime, dry: bool) -> list[str]:
    """Archiva del log vivo las líneas terminales viejas a `archivo/log-AAAA-MM`.

    Mueve la línea cuya entrada tiene certificado terminal (`_finales_lanzar`)
    y sello (`ts`, o `created`) más viejo que `LANZAR_LOG_HORAS`, agrupada por
    el mes de SU sello. Sin id, sin sello o rota: se queda viva, nunca se
    pierde. Con `dry` lista sin mover. Antes de mover escribe el respaldo
    `archivo/log-respaldo-AAAAMMDD-HHMMSS` y lo verifica por relectura byte a
    byte: si no calza, no se mueve nada.
    """
    import core.records as registros
    from core.records import LANZAR_DIR

    root = os.path.join(gestion.raiz_gestion(repo), "inbox")
    qdir = queue_dir(root)
    log = os.path.join(qdir, "log")
    try:
        with open(log, encoding="utf-8") as f:
            crudo = f.read()
    except OSError:
        return []
    lineas = crudo.splitlines()
    if not lineas:
        return []
    finales = _finales_lanzar(qdir)
    limite = now.timestamp() - LANZAR_LOG_HORAS * 3600
    quedan, por_mes = [], {}
    for linea in lineas:
        try:
            datos = json.loads(linea)
        except ValueError:
            quedan.append(linea)
            continue
        pid = datos.get("id") if isinstance(datos, dict) else None
        sello = datos.get("ts") or datos.get("created") if isinstance(datos, dict) else None
        t = registros.epoch(sello)
        if not pid or t is None or t > limite or pid not in finales:
            quedan.append(linea)
        else:
            por_mes.setdefault(registros.mes(sello, now), []).append(linea)
    if not por_mes:
        return []
    movidas = sorted(pid for pid in {json.loads(l).get("id") for l in
                                     sum(por_mes.values(), [])} if pid)
    if dry:
        return [f"{LANZAR_DIR}/log: {sum(len(v) for v in por_mes.values())} "
                f"líneas terminales (dry-run: no se movió nada)"]
    respaldo = os.path.join(qdir, "archivo",
                            f"log-respaldo-{now.strftime('%Y%m%d-%H%M%S')}")
    inbox.crear_dir_estado(os.path.dirname(respaldo))
    with inbox.abrir_estado(respaldo, "w", encoding="utf-8") as f:
        f.write(crudo)
    with open(respaldo, encoding="utf-8") as f:
        if f.read() != crudo:
            print(f"warn: {respaldo}: el respaldo no calza; no se mueve nada",
                  file=sys.stderr)
            return []
    for mes, filas in sorted(por_mes.items()):
        # Dos líneas iguales son dos decisiones: nunca se deduplica.
        append_new(os.path.join(qdir, "archivo", f"log-{mes}"),
                   filas, "", dry, dedup=False)
    with inbox.abrir_estado(log, "r+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        try:
            actuales = f.read().splitlines()
            # Ids archivados, no líneas: un append concurrente con el mismo id
            # ya quedó archivado (una segunda pasada a lo sumo duplica).
            movidos = set(movidas)
            finales_vivo = [l for l in actuales if _id_de(l) not in movidos]
            f.seek(0)
            f.write("\n".join(finales_vivo) + ("\n" if finales_vivo else ""))
            f.truncate()
        finally:
            fcntl.flock(f, fcntl.LOCK_UN)
    return [f"{LANZAR_DIR}/log: {sum(len(v) for v in por_mes.values())} "
            f"líneas a {LANZAR_DIR}/archivo/log-AAAA-MM"]


# El cuerpo del antiguo `lanzar` ya no decide el mes: lo delega a
# `registros.mes`. El alias conserva el contrato cerrado de PODA-LANZAR.
lanzar = _poda_recibos


def directives(repo: str, dry: bool) -> list[str]:
    done = []
    gr = gestion.raiz_gestion(repo)
    for path in sorted(glob.glob(os.path.join(gr, "focus", "**", "*.md"), recursive=True)):
        if path.endswith("-archivo.md"):
            continue
        with open(path, encoding="utf-8") as f:
            lines = f.read().splitlines()
        end = next((i for i, l in enumerate(lines) if re.match(r"^##\s+Archived\s*$", l)), None)
        top = len(lines) if end is None else end
        moving = [i for i, l in enumerate(lines[:top])
                  if l.startswith("| D-") and DONE.match(cells(l)[-1])]
        if not moving:
            continue
        table = next((l for l in lines if l.startswith("| Id |")), "| Id | Kind | Scope | Human's words | Date | Status |")
        gone = set(moving)
        kept = [l for i, l in enumerate(lines[:top]) if i not in gone]
        rest = lines[top:] if end is not None else ["", "## Archived", "", table, "|" + "---|" * len(cells(table))]
        archived = set(rest)
        rest += [lines[i] for i in moving if lines[i] not in archived]
        if not dry:
            with open(path, "w", encoding="utf-8") as f:
                f.write("\n".join(kept + rest) + "\n")
        done.append(f"{os.path.relpath(path, repo)}: {len(moving)} directivas a ## Archived")
    return done


def duraciones(repo: str, dry: bool = False) -> list[str]:
    """Recorta `.sesiones/duraciones-tests.jsonl` a la ventana por test.

    Decisión del dueño 2026-11-26: lo recortado se DESCARTA; no hay archivo
    mensual. El tope por test solo mira las últimas `VENTANA_TEST` corridas,
    así que `frontera.historial_duraciones` devuelve lo mismo. Mismo inode y
    candado que el `append` del cronómetro (`relay gate`, DURATIONS en delivery.rs).
    """
    ruta = os.path.join(gestion.raiz_gestion(repo), ".sesiones", frontera.DURACIONES)
    try:
        f = open(ruta, "r" if dry else "r+", encoding="utf-8")
    except FileNotFoundError:
        return []
    with f:
        fcntl.flock(f, fcntl.LOCK_SH if dry else fcntl.LOCK_EX)
        try:
            lineas = f.read().splitlines(keepends=True)
            conservar = frontera.indices_ventana_duraciones(lineas)
            quedan = [lineas[i] for i in sorted(conservar)]
            recortadas = len(lineas) - len(quedan)
            if recortadas and not dry:
                f.seek(0)
                f.write("".join(quedan))
                f.truncate()
        finally:
            fcntl.flock(f, fcntl.LOCK_UN)
    if not recortadas:
        return []
    return [f"{frontera.DURACIONES}: {recortadas} líneas recortadas "
            f"({len(lineas)} → {len(quedan)}, ventana {frontera.VENTANA_TEST})"]


def archive(repo: str, now: datetime.datetime | None = None, dry: bool = False,
            tables: bool = False) -> list[str]:
    now = now or datetime.datetime.now().astimezone()
    gr = gestion.raiz_gestion(repo)
    root = os.path.join(gr, "inbox")
    done = []
    if os.path.isdir(root):
        done += mailboxes(root, now, dry)
    done += podar_registros(gr, now, dry)
    if tables:
        # Primero el STATUS: una fila que sale en esta pasada deja su recibo
        # elegible para la poda del mismo ciclo.
        done += statuses(repo, dry) + directives(repo, dry)
    return done + _poda_recibos(repo, now, dry) + lanzar_log(repo, now, dry) + duraciones(repo, dry)


def main(argv: list[str]) -> int:
    if not argv or argv[0].startswith("-"):
        print(__doc__, file=sys.stderr)
        return 2
    print("\n".join(archive(os.path.abspath(argv[0]), dry="--dry-run" in argv, tables="--tableros" in argv)) or "nada que archivar")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
