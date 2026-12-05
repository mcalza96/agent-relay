"""ESTRUCTURA-CORTE-INBOX: PO proactivo, oportunidades y decisiones pendientes."""
from __future__ import annotations

import datetime
import glob
import json
import os
import re
import subprocess

import messaging.to_owner as al_dueno
import core.roles as roles
import messaging.routing as ruteo
import core.thresholds as umbrales
from core import main as refmain, reposo
from core.lecturas import items_nuevos
from messaging import store
from messaging.store import FMT, SISTEMA, Message, mailboxes, messages, estado_celda as estado


# --- PO-PROACTIVO: `check` avisa al PO cuando cambia (reusa recibos, lineas, vigilancia) ---
OPO_TERMINAL = ("closed", "dropped", "descartado", "fusionado")


def _linea_activa(ln: dict) -> bool:
    """Único predicado: `_linea_en_main` es None ⇒ activa (o duda, fail-closed)."""
    return _linea_en_main(ln.get("project") or "", ln.get("branch") or "",
                          ln.get("base")) is None


def linea_activa(ln: dict) -> bool:
    """Entrada pública del predicado para otros módulos (sin tocar su privado)."""
    return _linea_activa(ln)


def _lineas_abiertas(root: str) -> list[dict]:
    """Líneas activas de `.lineas/*.json`, según su rama contra origin/main."""
    try:
        rutas = sorted(glob.glob(os.path.join(root, ".lineas", "*.json")))
    except OSError:
        return []
    lineas = []
    for path in rutas:
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if isinstance(datos, dict) and datos.get("branch") and _linea_activa(datos):
            lineas.append(datos)
    return lineas


def _pms_libres(root: str, db) -> list[str]:
    """PMs que pueden lanzar: sin tope por PM (CUPO-REAL); solo MAX_GLOBAL.

    Ni PR abierto ni dev corriendo ocupan: se congela la línea, no el trabajo.
    """
    return sorted(pm for pm in store.mailboxes(root)
                  if pm != roles.po(root) and roles.es_buzon_gestionado(pm))


def _minutos(texto: str, today: datetime.datetime) -> float | None:
    """Minutos entre `today` y Updated (FMT); sin hora, fail-closed."""
    try:
        momento = datetime.datetime.strptime(texto.strip(), FMT)
    except ValueError:
        m = re.match(r"(\d{4}-\d{2}-\d{2})", (texto or "").strip())
        if not m:
            return None
        try:
            dia = datetime.datetime.strptime(m.group(1), "%Y-%m-%d").date()
        except ValueError:
            return None
        if dia >= today.date():  # hoy (o futuro): sin hora no se sabe la edad
            return None
        momento = datetime.datetime.combine(dia, datetime.time(23, 59),
                                             tzinfo=today.tzinfo)
    return reposo.minutos_despierto(momento, today)


def edad_fila(celdas: list[str], today: datetime.datetime) -> float | None:
    """Minutos desde Updated (o la fecha en State) de la fila, o None."""
    actual = celdas[6].strip() if len(celdas) > 6 else ""
    minutos = _minutos(actual, today) if actual else None
    if minutos is None:
        m = re.search(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} [+-]\d{4}", estado(celdas))
        minutos = _minutos(m.group(0), today) if m else None
    return minutos


def fecha_del_hecho(texto: str, today: datetime.datetime) -> str:
    """AVISO-ESCALADO-UNA-VEZ: la fecha del hecho, nunca «hace N min».

    El tiempo transcurrido cambia en cada pasada, así que el texto de la
    oportunidad no puede llevarlo: se sustituye por la fecha de la pasada y
    el texto queda estable mientras no cambie el hecho.
    """
    return re.sub(r"\bhace\s+\d+\s+min\b", f"el {today.date().isoformat()}", texto)


def _linea_en_main(project: str, branch: str, base: str | None) -> str | None:
    """SHA de main si el head ya está ahí; None si activo, '' si la rama no existe."""
    if not project or not branch:
        return None
    try:
        rama = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch],
                              capture_output=True, text=True)
        if rama.returncode:
            return ""  # rama retirada: no está activa, aunque quede el registro
        head = rama.stdout.strip()
        if not head:
            return ""
        if base and head == base:
            return None  # recién abierta: activa sin commits propios
        sha_main = refmain.sha(project)
        if not sha_main:
            return None
        viejo = subprocess.run(["git", "-C", project, "merge-base",
                                "--is-ancestor", head, sha_main], capture_output=True)
        return sha_main if viejo.returncode == 0 else None
    except Exception:
        return None


def _orden_drop(gestion: str, t: str) -> str:
    return f"python3 scripts/relay.py status marcar {gestion} {t} dropped --nota <porque>"


def _visto_tecnico(reg: dict) -> bool:
    """Visto del técnico: clave neutral, con la histórica como reserva de lectura."""
    return bool(reg.get("tecnica", reg.get(roles.BUZON_TECNICO_HISTORICO, False)))


def _previo_vigilancia(estado: dict) -> dict:
    """Vigilancia previa: único punto para el cálculo de oportunidades."""
    return {t: (bool(r.get("po")), _visto_tecnico(r))
            for t, r in ((estado.get("vigilancia") or {}).items())
            if isinstance(r, dict)}


def _oportunidades(root: str, gestion: str, today: datetime.datetime, db, estado: dict,
                   filas: list, previo: dict, lanz: list[dict] | None = None,
                   cupo: tuple[str, str] = ("", "")) -> tuple[list[str], list[str]]:
    """Cada ítem va a quien debe actuar; al PO solo lo que no tiene dueño.

    La clave de EVENTOS-ESPERA-B es `(hecho, objeto, head, buzón)`: un solo
    mensaje por hecho. Si el `[encargo]` sigue sin leer pasado
    `aviso_pm_sin_leer_min`, el PO recibe el ítem una vez como
    `oportunidad-escalada`, con la misma clave. Sin PM resoluble, y los ítems
    que piden decisión del PO, siguen con `[oportunidades]` de siempre.
    """
    from board.pending import oportunidades_items, oportunidades_lineas

    def ya_enviado(clase, objeto, head):
        try:
            return ruteo.hecho_enviado(root, clase, objeto, head)
        except Exception:
            return False  # fail-open: si el índice no se lee, se emite

    items, quietas, flags_q, rutas = oportunidades_items(
        root, gestion, today, filas, previo, lanz, corte_arranque(estado, today),
        db, estado, ya_enviado=ya_enviado)
    for texto, clave, pm in quietas:  # el aviso va al PM de la línea, no al PO
        sha = re.search(r"entrega ([0-9a-f]{12}) sin integrar", texto)
        clave += f":{sha.group(1) if sha else 'vacía'}"  # M-775: otra entrega, otro atasco
        if not any(clave in m.text for m in store.messages(root, pm)):
            ruteo.enviar(root, "tecnico", "check", f"[encargo] {texto} [{clave}]", pm=pm)

    buzon_po = roles.po(root)
    umbral = float(umbrales.leer(root).get("aviso_pm_sin_leer_min", 30))
    flags: list[str] = list(flags_q)
    po_items: list[tuple[str, str]] = []
    for (texto, clave), ruta in zip(items, rutas):
        texto = fecha_del_hecho(texto, today)
        pm = ruta.get("pm") or ""
        objeto, head = ruta.get("objeto") or clave, ruta.get("head") or ""
        if ruta.get("categoria") == "po" or not roles.es_buzon_gestionado(pm, root):
            po_items.append((texto, clave))  # sin dueño: sigue al PO como hoy
            continue
        marca = f"[{clave}:{head}]"
        ruteo.enviar(root, "tecnico", "check", f"[encargo] {texto} {marca}",
                     pm=pm, hecho="oportunidad", objeto=objeto, head=head)
        for m in store.messages(root, pm):
            if not m.unread or not m.text.startswith("[encargo]") or marca not in m.text:
                continue
            edad = _minutos(m.sent, today)
            if edad is None or edad >= umbral:
                # AVISO-ESCALADO-UNA-VEZ: hecho único por (clase, objeto, head,
                # buzón) en el índice existente; leída o no, sin cambio de head
                # no se reenvía. El buzón es el del rol de la clase `decision`.
                if ya_enviado("oportunidad-escalada", objeto, head):
                    break
                ruteo.enviar(root, "decision", "check",
                             f"[encargo] oportunidad escalada: {texto} {marca}",
                             hecho="oportunidad-escalada", objeto=objeto, head=head)
                flags.append(f"PO: oportunidad escalada {clave}")
                break

    if cupo[1]:
        por_pm = {item.get("ticket"): item.get("pm") for item in (lanz or [])}
        for ticket in str(cupo[1]).split("|"):
            pm = por_pm.get(ticket) or ""
            if not roles.es_buzon_gestionado(pm, root):
                po_items.append((f"cupo ocioso: {ticket}", f"cupo:{ticket}"))
                continue
            # «ocioso» y «lanzable» son dos hechos: cada uno conserva su fila.
            ruteo.enviar(root, "tecnico", "check",
                         f"[encargo] cupo ocioso: {ticket} [{ticket}:ocioso]",
                         pm=pm, hecho="oportunidad-ociosa", objeto=ticket, head="ocioso")

    lineas = oportunidades_lineas(items, quietas)
    opo = estado.setdefault("oportunidades", {})
    if not isinstance(opo, dict):
        opo = estado["oportunidades"] = {}
    avisados = estado.setdefault("avisados", {})
    if not isinstance(avisados, dict):
        avisados = estado["avisados"] = {}
    claves = [f"opo:{c}" for _, c in po_items]
    nuevas = set(items_nuevos(avisados, f"oportunidades:{buzon_po}", claves))
    nuevos = [(t, e) for t, e in po_items if f"opo:{e}" in nuevas]
    if nuevos:
        detalle = " · ".join(t for t, _ in nuevos)
        ruteo.enviar(root, "decision", "check", f"[oportunidades] ({len(nuevos)}): {detalle}")
        flags.append(f"PO: [oportunidades] {len(nuevos)} items "
                     f"({', '.join(e for _, e in nuevos)})")
    firma = "\n".join(c for _, c in items) + (f"\ncupo:{cupo[1]}" if cupo[1] else "")
    if items:
        opo["firma"] = firma
    else:
        opo.pop("firma", None)
    return lineas, flags


def corte_arranque(estado: dict, today: datetime.datetime) -> datetime.datetime:
    """Corte = primera corrida guardada en el estado; sin estado, la fija hoy."""
    raw = estado.get("corte_arranque") if isinstance(estado, dict) else None
    if isinstance(raw, str):
        try:
            return datetime.datetime.strptime(raw, FMT)
        except ValueError:
            pass
    estado["corte_arranque"] = today.strftime(FMT)
    return today


def _desde_corte(m: Message, corte: datetime.datetime) -> bool:
    """R5 (fix 1): el mensaje cuenta si es posterior al corte de arranque
    (momento de la primera corrida, en estado). Fecha ilegible: cuenta (no
    se pierde un pendiente por un formato malo)."""
    try:
        return datetime.datetime.strptime(m.sent, FMT) >= corte
    except ValueError:
        return True


def _posterior(pm2: str, m2: Message, pm: str, m: Message,
                 orden: dict[tuple[str, str], int]) -> bool:
    """M-629 (R4 fix 1): mismo buzón manda el orden de fila; entre buzones,
    la fecha (el PO responde en el buzón del PM, que se enumera primero)."""
    o1, o2 = orden[(pm, m.id)], orden[(pm2, m2.id)]
    if o2 != o1:
        if o2 > o1:
            return True
        try:
            t1 = datetime.datetime.strptime(m.sent, FMT)
            t2 = datetime.datetime.strptime(m2.sent, FMT)
        except ValueError:
            return False
        return t2 >= t1
    return False


def _fecha_estricta(m2: Message, m: Message) -> bool:
    try:
        return datetime.datetime.strptime(m2.sent, FMT) > datetime.datetime.strptime(m.sent, FMT)
    except ValueError:
        return False


_CACHE_DECISIONES: dict = {}


def decisiones_pendientes(root: str, corte: datetime.datetime) -> list[tuple[str, Message]]:
    """Pendientes que exigen acción sin salida observable (OBLIGACION-ABIERTA, R2-R5)."""
    todas: list[tuple[str, Message]] = [(pm, m) for pm in store.mailboxes(root)
                                        for m in store.messages(root, pm)]
    cerrados = al_dueno.recibos_cerrados(root)
    clave = (os.path.abspath(root), corte, tuple((pm, m.id, m.text, m.unread) for pm, m in todas), tuple(sorted(cerrados)))
    if clave in _CACHE_DECISIONES:
        return _CACHE_DECISIONES[clave]
    orden = {(pm, m.id): i for i, (pm, m) in enumerate(todas)}
    citas: dict[str, list[tuple[str, Message]]] = {}
    for pm2, m2 in todas:
        for cid in re.findall(r"\bM-\d+\b", m2.text):
            citas.setdefault(cid, []).append((pm2, m2))
    mergeadas = al_dueno.prs_mergeadas(root)
    exigentes = [(pm, m) for pm, m in todas
                 if al_dueno.exigente(m, root, pm, mergeadas, cerrados) and _desde_corte(m, corte)]
    pendientes = []
    for pm, m in exigentes:
        pat = re.compile(r"\b" + re.escape(pm) + r"\s+" + re.escape(m.id) + r"\b")
        if not any((pm2, m2) != (pm, m)
                   and (pat.search(m2.text) or pm2 in (pm, m.sender)) and (
                       re.match(r"\[respuesta\](?:\s|$)", m2.text, re.I)
                       and (orden[(pm2, m2.id)] > orden[(pm, m.id)] if pm2 == pm
                            else _fecha_estricta(m2, m))
                       or m2.sender not in SISTEMA
                       and _posterior(pm2, m2, pm, m, orden))
                   for pm2, m2 in citas.get(m.id, ())):
            pendientes.append((pm, m))
    if len(_CACHE_DECISIONES) > 8: _CACHE_DECISIONES.clear()
    _CACHE_DECISIONES[clave] = pendientes
    return pendientes
