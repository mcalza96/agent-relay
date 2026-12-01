#!/usr/bin/env python3
"""Partes de `observe.dream` · Medición de PM/PO con datos existentes (buzón, wakes, gates).

Código movido sin cambios de comportamiento (ESTRUCTURA-CORTE-DREAM).
"""
from __future__ import annotations

import datetime
import glob
import os
import re
import statistics
import messaging.mailbox as inbox_mod
import core.records as registros
import core.roles as roles
from observe.pulse import _corridas_gate, _rojo_sin_fix_estado
from core.signatures import _parse_iso, _consciente, _p90


# DREAM-PMPO §1 (dueño vía claude M-767, PO M-272, fase 1, solo medir): PM
# y PO con datos existentes, sin instrumentar ni leer sesiones vivas.
# `pmpo <gestion>` cruza el buzón (<gestion>/inbox, vivo + archivo),
# `<gestion>/inbox/.wakes.log` (+ archivo) y `<gestion>/.sesiones/gates.jsonl`:
# 1. respuesta envío→ack (mediana y p90) por buzón; 2. [bloqueo] hasta su
# resolución; 3. rework por ticket (devoluciones de claude + gates rojos);
# 4. mensajes y wakes por ticket cerrado. Solo mide: sin umbrales ni avisos.
#
# Definiciones cerradas (prototipo en agent-relay, lo no separable no se
# inventa): respuesta = leído − enviado de cada mensaje con ambos sellos
# válidos (piso 0 ante skew, como DREAM-CICLO); resolución del bloqueo =
# primer mensaje posterior en el mismo buzón con otro remitente fuera del
# sistema (inbox.SISTEMA nunca responde, R5): posterior = sello mayor, o
# mismo minuto con id mayor (el sello tiene precisión de minuto; un id menor
# nunca resuelve aunque el sello alcance); ticket = archivo
# `epic-*/tickets/*.md` de la gestión (su nombre sin extensión); devolución =
# mensaje de `claude` cuya etiqueta inicial es `[devuelto]` o `[bloqueo]`
# (una cita en el cuerpo no cuenta) que nombra el ticket; gate rojo = corrida
# de gate (sin etapa o etapa `fusionado`, lector `_corridas_gate`) con
# resultado distinto de ok (rojo o tope); cerrado = aviso de
# `mergear` con `integrado: PR #N mergeado` que lo nombra, o fila `closed` en
# `epic-*/STATUS.md`.


ETIQUETA_INICIAL_PMPO = re.compile(r"^\s*\[([^\[\]]+)\]")
DEVOLUCION_PMPO = frozenset({"bloqueo", "devuelto"})
INTEGRADO_PMPO = re.compile(r"integrado:\s*PR\s*#\d+\s*mergeado",
                            re.IGNORECASE)
CERRADO_ESTADO_PMPO = re.compile(r"closed(?![\w-])")
ID_TICKET_PMPO = re.compile(r"^([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)")
NUM_MENSAJE_PMPO = re.compile(r"^M-(\d+)$")


def _es_devolucion_pmpo(texto: str) -> bool:
    """Etiqueta inicial `[devuelto]` o `[bloqueo]` (cita en el cuerpo no)."""
    m = ETIQUETA_INICIAL_PMPO.match(texto or "")
    return bool(m and m.group(1).strip().lower() in DEVOLUCION_PMPO)


def _num_mensaje_pmpo(mid: str) -> int | None:
    """Número del id `M-N` o None si no calza."""
    m = NUM_MENSAJE_PMPO.match(mid or "")
    return int(m.group(1)) if m else None


def tickets_pmpo(gestion: str) -> set[str]:
    """Conjunto de tickets: nombres (sin `.md`) de `epic-*/tickets/*.md`."""
    out = set()
    for path in glob.glob(os.path.join(gestion, "epic-*", "tickets",
                                       "*.md")):
        out.add(os.path.basename(path)[:-3])
    return out


def _cerrados_status_pmpo(gestion: str, tickets: set[str]) -> set[str]:
    """Tickets del conjunto con fila `closed` en `epic-*/STATUS.md`."""
    import board.status as status  # perezoso: el lector único del tablero vive en status.py
    out = set()
    for _, _, celdas in status.filas(gestion):
        if celdas[0].lower() == "ticket":
            continue
        m = ID_TICKET_PMPO.match(celdas[0])
        if (m and m.group(1) in tickets
                and CERRADO_ESTADO_PMPO.match(celdas[3].strip())):
            out.add(m.group(1))
    return out


def cerrados_pmpo(grupos: dict[str, list], gestion: str,
                  tickets: set[str]) -> set[str]:
    """Tickets cerrados: aviso de `mergear` con integrado que los nombra, o
    fila `closed` en STATUS. `OK para mergear?` (pregunta, otro remitente)
    no cierra."""
    out = _cerrados_status_pmpo(gestion, tickets)
    for msgs in grupos.values():
        for m in msgs:
            if (m.sender == "mergear"
                    and INTEGRADO_PMPO.search(m.text or "")):
                for t in _tickets_pmpo(m.text, tickets):
                    out.add(t)
    return out


def _tickets_pmpo(texto: str, tickets: set[str]) -> list[str]:
    """Tickets del conjunto nombrados en el texto (M-N son mensajes).

    Búsqueda por conjunto, no extracción por regex: los nombres con
    minúscula o sin guion (DREAM-F2b, WAKES) nunca calzan con un patrón
    mayúsculas-con-guion. Los bordes evitan que un nombre prefijo de otro
    (DREAM-X en DREAM-XY) cuente.
    """
    if not texto or not tickets:
        return []
    return sorted(t for t in tickets
                  if t in texto and re.search(
                      r"(?<![A-Za-z0-9_-])" + re.escape(t)
                      + r"(?![A-Za-z0-9_-])", texto))


def _sello_pmpo(texto: str) -> datetime.datetime | None:
    """datetime del sello del buzón (formato inbox o ISO) o None."""
    if not isinstance(texto, str) or not texto.strip():
        return None
    try:
        return datetime.datetime.strptime(texto.strip(), inbox_mod.FMT)
    except ValueError:
        return _consciente(_parse_iso(texto)) if _parse_iso(texto) else None


def buzones_pmpo(root: str) -> dict[str, list]:
    """{buzón: [Message]} del vivo más el archivo (archivar mueve, no duplica).

    El vivo son los `*.md` directos de `root`; el archivo,
    `archivo/<buzón>-AAAA-MM.md` (mismo formato, ver inbox.ARCHIVED).
    """
    if not os.path.isdir(root):
        raise ValueError(f"sin buzón en {root}")
    grupos: dict[str, list] = {}
    for path in sorted(glob.glob(os.path.join(root, "*.md"))):
        buzon = os.path.basename(path)[:-3]
        grupos.setdefault(buzon, []).extend(
            inbox_mod.messages(root, buzon))
    arch = os.path.join(root, "archivo")
    if os.path.isdir(arch):
        for path in sorted(glob.glob(os.path.join(arch, "*.md"))):
            m = inbox_mod.ARCHIVED.match(os.path.basename(path))
            if not m:
                continue
            try:
                with open(path, encoding="utf-8") as f:
                    texto = f.read()
            except OSError:
                continue
            grupos.setdefault(m.group("pm"), []).extend(
                inbox_mod.parse(texto))
    return grupos


def gates_pmpo(gestion: str) -> list[dict]:
    """Corridas de gate de `.sesiones/gates.jsonl` (ausente = sin filas).

    Pasa por el lector único `_corridas_gate`: sin etapa o fusionado.
    """
    return _corridas_gate(registros.filas_jsonl(gestion, "gates"))


def wakes_pmpo(root: str) -> list[tuple[str, list[str]]]:
    """[(buzón, [ids])] de cada `woke` del `.wakes.log` vivo + archivo.

    El parser de wakes vive en `registros` (punto único): lo comparten esta
    vista y `observa.observa_wakes`.
    """
    return [(e["buzon"], e["ids"])
            for e in registros.wakes(registros.gestion_de(root)) if e["woke"]]


def _num_pmpo(valor) -> str:
    if valor is None:
        return "sin dato"
    f = float(valor)
    return str(int(f)) if f.is_integer() else f"{f:.1f}"


def respuesta_pmpo(grupos: dict[str, list]) -> dict[str, dict]:
    """{buzón: {n, mediana_s, p90_s}} del envío→ack (solo sellos válidos)."""
    out = {}
    for buzon in sorted(grupos):
        lats = []
        for m in grupos[buzon]:
            if m.unread:
                continue
            env, leido = _sello_pmpo(m.sent), _sello_pmpo(m.read)
            if env is None or leido is None:
                continue
            lats.append(max(0.0, (leido - env).total_seconds()))
        lats.sort()
        if not lats:
            out[buzon] = {"n": 0, "mediana_s": None, "p90_s": None}
        else:
            out[buzon] = {"n": len(lats),
                           "mediana_s": statistics.median(lats),
                           "p90_s": _p90(lats)}
    return out


def bloqueos_pmpo(grupos: dict[str, list]) -> list[dict]:
    """Un dict por bloqueo: buzón, id, segundos hasta la primera respuesta
    posterior en el mismo buzón con otro remitente fuera del sistema, o
    None/None sin resolución (nadie respondió después).

    Bloqueo = etiqueta inicial `[devuelto]` o `[bloqueo]` (un `[encargo]`
    que cita `'[bloqueo]'` en el cuerpo no cuenta). Posterior = sello mayor,
    o mismo minuto con id mayor; un id menor nunca resuelve. Los bloqueos
    del sistema (wake, check, barrido, lanzador) no cuentan
    como bloqueos: nunca exigen respuesta (R5 en inbox.py), son la escalada,
    no el trabajo detenido.
    """
    filas = []
    for buzon in sorted(grupos):
        fechados = sorted(((s, m) for m in grupos[buzon]
                           for s in [_sello_pmpo(m.sent)] if s is not None),
                          key=lambda par: par[0])
        for t0, m in fechados:
            if (m.sender in inbox_mod.SISTEMA
                    or not _es_devolucion_pmpo(m.text)):
                continue
            n0 = _num_mensaje_pmpo(m.id)
            fin = None
            for t1, r in fechados:
                if (t1 >= t0 and r is not m and r.sender != m.sender
                        and r.sender not in inbox_mod.SISTEMA):
                    n1 = _num_mensaje_pmpo(r.id)
                    if n0 is not None and n1 is not None:
                        if n1 <= n0:
                            continue
                    elif t1 <= t0:
                        continue
                    fin = (t1, r)
                    break
            if fin is None:
                filas.append({"buzon": buzon, "id": m.id, "segundos": None,
                              "resuelto_por": None})
            else:
                filas.append({"buzon": buzon, "id": m.id,
                              "segundos": max(
                                  0.0, (fin[0] - t0).total_seconds()),
                              "resuelto_por": fin[1].id})
    return filas


def rework_pmpo(grupos: dict[str, list], gates: list[dict],
               tickets: set[str], base=None) -> list[dict]:
    """Por ticket: devoluciones del técnico con etiqueta inicial
    `[devuelto]`/`[bloqueo]` que lo nombran +
    corridas de gate no-ok (`_corridas_gate`) de tickets del conjunto.

    Solo tickets con al menos una vuelta (un gate ok solo no es rework);
    `prs` = PRs con gate no-ok ordenados (vacío si solo hubo devolución).
    Un [aviso] del técnico que nombra el ticket no es devolución. El buzón
    del técnico lo resuelve `roles.tecnica(base)`.
    """
    tecnico = roles.tecnica(base)
    devol: dict[str, int] = {}
    for msgs in grupos.values():
        for m in msgs:
            if m.sender != tecnico:
                continue
            if not _es_devolucion_pmpo(m.text):
                continue
            for t in _tickets_pmpo(m.text, tickets):
                devol[t] = devol.get(t, 0) + 1
    rojos: dict[str, dict] = {}
    for fila in gates or []:
        if not isinstance(fila, dict) or fila.get("resultado") == "ok":
            continue
        t = fila.get("ticket")
        if not t or str(t) not in tickets:
            continue
        g = rojos.setdefault(str(t), {"n": 0, "prs": set()})
        g["n"] += 1
        if fila.get("pr") is not None:
            try:
                g["prs"].add(int(fila["pr"]))
            except (TypeError, ValueError):
                pass
    filas = []
    for t in sorted(set(devol) | set(rojos)):
        prs = sorted(rojos.get(t, {}).get("prs", set()))
        filas.append({"ticket": t, "devoluciones": devol.get(t, 0),
                      "gates_rojos": rojos.get(t, {"n": 0})["n"],
                      "prs": prs})
    return filas


def costo_pmpo(grupos: dict[str, list],
               wakes: list[tuple[str, list[str]]],
               tickets: set[str], cerrados: set[str]) -> list[dict]:
    """Por ticket cerrado: mensajes que lo nombran + wakes que los anunciaron.

    Los ids del wake viven en el buzón de su línea; un wake de otro buzón
    no cuenta aunque el número coincida. `cerrados` sale de `cerrados_pmpo`
    (aviso mergear o fila closed); sin cierre no sale.
    """
    propios: dict[str, set] = {}
    for buzon, msgs in grupos.items():
        for m in msgs:
            for t in _tickets_pmpo(m.text, tickets):
                propios.setdefault(t, set()).add((buzon, m.id))
    conteo: dict[str, int] = {}
    for buzon, ids in wakes or []:
        for mid in ids:
            for t in cerrados:
                if (buzon, mid) in propios.get(t, set()):
                    conteo[t] = conteo.get(t, 0) + 1
                    break
    return [{"ticket": t, "mensajes": len(propios.get(t, set())),
             "wakes": conteo.get(t, 0)} for t in sorted(cerrados)]


def pmpo(gestion: str) -> str:
    """Mide PM/PO con datos existentes (solo lee: buzón, wakes, gates)."""
    root = os.path.join(gestion, "inbox")
    grupos = buzones_pmpo(root)
    tickets = tickets_pmpo(gestion)
    resp = respuesta_pmpo(grupos)
    bloq = bloqueos_pmpo(grupos)
    rewr = rework_pmpo(grupos, gates_pmpo(gestion), tickets, base=root)
    cost = costo_pmpo(grupos, wakes_pmpo(root), tickets,
                      cerrados_pmpo(grupos, gestion, tickets))
    n_msgs = sum(len(v) for v in grupos.values())
    lineas = [f"pmpo: {gestion} ({len(grupos)} buzones, "
              f"{n_msgs} mensajes)",
              "respuesta envío→ack por buzón (s):"]
    for buzon in sorted(resp):
        r = resp[buzon]
        lineas.append(f"{buzon} | n={r['n']} | "
                      f"mediana={_num_pmpo(r['mediana_s'])} | "
                      f"p90={_num_pmpo(r['p90_s'])}")
    res = [b for b in bloq if b["segundos"] is not None]
    if res:
        vals = sorted(b["segundos"] for b in res)
        lineas.append(f"bloqueos: {len(bloq)} ({len(res)} resueltos, "
                      f"mediana={_num_pmpo(statistics.median(vals))}, "
                      f"p90={_num_pmpo(_p90(vals))}; "
                      f"{len(bloq) - len(res)} sin resolver)")
    else:
        lineas.append(f"bloqueos: {len(bloq)} "
                      f"({len(bloq) - len(res)} sin resolver)")
    for b in bloq:
        if b["segundos"] is None:
            lineas.append(f"{b['buzon']} {b['id']} | sin resolver")
        else:
            lineas.append(f"{b['buzon']} {b['id']} | "
                          f"{_num_pmpo(b['segundos'])} s | "
                          f"resuelto por {b['resuelto_por']}")
    lineas.append("rework por ticket "
                  "(devoluciones del técnico + gates rojos):")
    if not rewr:
        lineas.append("sin rework")
    for r in rewr:
        prs = ",".join(str(p) for p in r["prs"]) if r["prs"] else "-"
        lineas.append(f"{r['ticket']} | devoluciones={r['devoluciones']} | "
                      f"gates_rojos={r['gates_rojos']} | prs={prs}")
    lineas.append("costo por ticket cerrado (mensajes + wakes):")
    if not cost:
        lineas.append("sin tickets cerrados")
    for c in cost:
        lineas.append(f"{c['ticket']} | mensajes={c['mensajes']} | "
                      f"wakes={c['wakes']}")
    return "\n".join(lineas) + "\n"
