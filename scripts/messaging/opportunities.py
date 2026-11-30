"""ESTRUCTURA-CORTE-INBOX: PO proactivo, oportunidades y decisiones pendientes."""
from __future__ import annotations

import datetime
import glob
import json
import os
import re
import subprocess

import al_dueno
import roles
import ruteo
import umbrales
from core import main as refmain
from core.lecturas import items_nuevos
from messaging.store import FMT, SISTEMA, Message, mailboxes, messages


def _superficie():
    """Módulo público (`messaging.mailbox`): los parches por nombre siguen vigentes."""
    from messaging import mailbox
    return mailbox


# --- PO-PROACTIVO: `check` avisa al PO cuando cambia (reusa recibos, lineas, vigilancia) ---
OPO_TERMINAL = ("closed", "dropped", "descartado", "fusionado")


def _linea_activa(ln: dict) -> bool:
    """Único predicado: `_linea_en_main` es None ⇒ activa (o duda, fail-closed)."""
    return _superficie()._linea_en_main(ln.get("project") or "", ln.get("branch") or "",
                          ln.get("base")) is None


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
        if isinstance(datos, dict) and datos.get("branch") and _superficie()._linea_activa(datos):
            lineas.append(datos)
    return lineas


def _pms_libres(root: str, db) -> list[str]:
    """PMs que pueden lanzar: sin tope por PM (CUPO-REAL); solo MAX_GLOBAL.

    Ni PR abierto ni dev corriendo ocupan: se congela la línea, no el trabajo.
    """
    return sorted(pm for pm in _superficie().mailboxes(root)
                  if pm != roles.po(root) and roles.es_buzon_gestionado(pm))


def _minutos(texto: str, today: datetime.datetime) -> float | None:
    """Minutos entre `today` y el texto (FMT, o solo fecha = medianoche)."""
    try:
        momento = datetime.datetime.strptime(texto.strip(), FMT)
    except ValueError:
        m = re.match(r"(\d{4}-\d{2}-\d{2})", (texto or "").strip())
        if not m:
            return None
        try:
            momento = datetime.datetime.strptime(m.group(1), "%Y-%m-%d")
        except ValueError:
            return None
        momento = momento.replace(tzinfo=today.tzinfo)
    return (today - momento).total_seconds() / umbrales.SEG_POR_MIN


def _edad_fila(celdas: list[str], today: datetime.datetime) -> float | None:
    """Minutos desde Updated (o la fecha en State) de la fila, o None."""
    from messaging.watch import _estado  # diferido: watch lee este módulo
    actual = celdas[6].strip() if len(celdas) > 6 else ""
    minutos = _minutos(actual, today) if actual else None
    if minutos is None:
        m = re.search(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} [+-]\d{4}", _estado(celdas))
        minutos = _minutos(m.group(0), today) if m else None
    return minutos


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
    """Aviso de oportunidades: cálculo compartido y solo lo nuevo por buzón."""
    from pendientes import oportunidades_items, oportunidades_lineas
    items, quietas, flags_q = oportunidades_items(
        root, gestion, today, filas, previo, lanz, _corte_arranque(estado, today), db, estado)
    for texto, clave, pm in quietas:  # el aviso va al PM de la línea, no al PO
        sha = re.search(r"entrega ([0-9a-f]{12}) sin integrar", texto)
        clave += f":{sha.group(1) if sha else 'vacía'}"  # M-775: otra entrega, otro atasco
        if not any(clave in m.text for m in _superficie().messages(root, pm)):
            ruteo.enviar(root, "tecnico", "check", f"[encargo] {texto} [{clave}]", pm=pm)
    lineas = oportunidades_lineas(items, quietas)
    flags: list[str] = list(flags_q)
    opo = estado.setdefault("oportunidades", {})
    if not isinstance(opo, dict):
        opo = estado["oportunidades"] = {}
    avisados = estado.setdefault("avisados", {})
    if not isinstance(avisados, dict):
        avisados = estado["avisados"] = {}
    buzon_po = roles.po(root)
    claves = [f"opo:{c}" for _, c in items] + ([f"cupo:{cupo[1]}"] if cupo[1] else [])
    nuevas = set(items_nuevos(avisados, f"oportunidades:{buzon_po}", claves))
    nuevos = [(t, e) for t, e in items if f"opo:{e}" in nuevas]
    cupo_nuevo = bool(cupo[1] and f"cupo:{cupo[1]}" in nuevas)
    if nuevos or cupo_nuevo:
        detalle = " · ".join(t for t, _ in nuevos)
        if cupo_nuevo:
            detalle += (" · " if detalle else "") + f"cupo ocioso: {cupo[0]}"
        ruteo.enviar(root, "decision", "check", f"[oportunidades] ({len(nuevos)}): {detalle}")
        flags.append(f"PO: [oportunidades] {len(nuevos)} items "
                     f"({', '.join(e for _, e in nuevos)})")
    firma = "\n".join(c for _, c in items) + (f"\ncupo:{cupo[1]}" if cupo[1] else "")
    if items:
        opo["firma"] = firma
    else:
        opo.pop("firma", None)
    return lineas, flags


def _corte_arranque(estado: dict, today: datetime.datetime) -> datetime.datetime:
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


def _decisiones_pendientes(root: str, corte: datetime.datetime) -> list[tuple[str, Message]]:
    """Pendientes que exigen acción sin salida observable (OBLIGACION-ABIERTA, R2-R5)."""
    todas: list[tuple[str, Message]] = [(pm, m) for pm in _superficie().mailboxes(root)
                                        for m in _superficie().messages(root, pm)]
    cerrados = al_dueno.recibos_cerrados(root)
    clave = (os.path.abspath(root), corte, tuple((pm, m.id, m.text, m.unread) for pm, m in todas), tuple(sorted(cerrados)))
    if clave in _CACHE_DECISIONES:
        return _CACHE_DECISIONES[clave]
    orden = {(pm, m.id): i for i, (pm, m) in enumerate(todas)}
    citas: dict[str, list[tuple[str, Message]]] = {}
    for pm2, m2 in todas:
        for cid in _superficie().re.findall(r"\bM-\d+\b", m2.text):
            citas.setdefault(cid, []).append((pm2, m2))
    mergeadas = al_dueno.prs_mergeadas(root)
    exigentes = [(pm, m) for pm, m in todas
                 if al_dueno.exigente(m, root, pm, mergeadas, cerrados) and _desde_corte(m, corte)]
    pendientes = []
    for pm, m in exigentes:
        pat = _superficie().re.compile(r"\b" + _superficie().re.escape(pm) + r"\s+" + _superficie().re.escape(m.id) + r"\b")
        if not any((pm2, m2) != (pm, m)
                   and (pat.search(m2.text) or pm2 in (pm, m.sender)) and (
                       _superficie().re.match(r"\[respuesta\](?:\s|$)", m2.text, _superficie().re.I)
                       and (orden[(pm2, m2.id)] > orden[(pm, m.id)] if pm2 == pm
                            else _fecha_estricta(m2, m))
                       or m2.sender not in SISTEMA
                       and _posterior(pm2, m2, pm, m, orden))
                   for pm2, m2 in citas.get(m.id, ())):
            pendientes.append((pm, m))
    if len(_CACHE_DECISIONES) > 8: _CACHE_DECISIONES.clear()
    _CACHE_DECISIONES[clave] = pendientes
    return pendientes
